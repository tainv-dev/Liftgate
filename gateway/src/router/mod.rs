//! Smart routing: requested model → primary target + ordered fallbacks.

pub mod breaker;

pub use breaker::{Guard, Permit};

use crate::config::{Config, ModelConfig, ProviderConfig};
use crate::protocol::RequestSignals;
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub struct ResolvedTarget {
    pub provider: ProviderConfig,
    pub model: ModelConfig,
    /// "provider/model".
    pub reference: String,
    /// "direct", "tier:flash", "background-guard", "multimodal-reroute", "default", "fallback", ...
    pub reason: String,
    pub effort_override: String,
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub primary: ResolvedTarget,
    pub fallbacks: Vec<ResolvedTarget>,
}

fn target(p: &ProviderConfig, m: &ModelConfig, reason: &str) -> ResolvedTarget {
    ResolvedTarget { provider: p.clone(), model: m.clone(), reference: format!("{}/{}", p.id, m.id), reason: reason.into(), effort_override: String::new() }
}

fn enabled_models(cfg: &Config) -> impl Iterator<Item = (&ProviderConfig, &ModelConfig)> {
    cfg.providers.iter().filter(|p| p.enabled).flat_map(|p| p.models.iter().filter(|m| m.enabled).map(move |m| (p, m)))
}

fn build_catalog(cfg: &Config) -> HashMap<String, ResolvedTarget> {
    let mut out = HashMap::new();
    for (p, m) in enabled_models(cfg) {
        let t = target(p, m, "");
        out.insert(t.reference.to_lowercase(), t.clone());
        out.insert(m.id.to_lowercase(), t.clone());
        if !m.alias.is_empty() {
            out.insert(m.alias.to_lowercase(), t);
        }
    }
    out
}

fn lookup(catalog: &HashMap<String, ResolvedTarget>, key: &str) -> Option<ResolvedTarget> {
    let k = key.trim().to_lowercase();
    if k.is_empty() {
        return None;
    }
    catalog.get(&k).cloned()
}

pub fn clean_requested_model(raw: &str, prefix: &str) -> String {
    let s = raw.trim();
    let s = s.strip_prefix("models/").unwrap_or(s);
    let s = if prefix.is_empty() { s } else { s.strip_prefix(prefix).unwrap_or(s) };
    s.trim().to_string()
}

pub fn detect_tier_key(req: &str) -> &'static str {
    let l = req.trim().to_lowercase();
    let gem = l.starts_with("gemini-");
    if l == "flash_lite" || l == "flash-lite" || l == "liftgate-lite" || l == "moonagy-lite" || (gem && (l.contains("flash-lite") || l.contains("flash_lite"))) {
        "flash_lite"
    } else if l == "flash" || l == "liftgate-fast" || l == "moonagy-fast" || l == "fast" || (gem && l.contains("flash")) {
        "flash"
    } else if l == "pro" || l == "liftgate-pro" || l == "moonagy-pro" || l == "deep" || l == "max" || (gem && ["-pro", "neon", "carbon", "argon"].iter().any(|k| l.contains(k))) {
        "pro"
    } else {
        ""
    }
}

/// Antigravity's Orchestrator/coordinator mode selector (not a real model).
pub fn is_orchestrator_placeholder(req: &str) -> bool {
    let l = req.trim().to_lowercase();
    l == "gemini-pro-coordinator" || l == "gemini-pro-orchestrator" || l.starts_with("gemini-pro-orchestrator-")
}

/// Detects non-interactive utility calls (titles, /compact summaries). Only the
/// flash_lite tier is background unconditionally; anything else must be small
/// AND match a utility hint, so real turns are never rerouted by accident.
pub fn is_background_utility_request(req_model: &str, sig: &RequestSignals) -> bool {
    let l = req_model.to_lowercase();
    if l == "flash_lite" || l.contains("flash-lite") || l.contains("flash_lite") {
        return true;
    }
    if sig.has_image || sig.has_video || sig.has_tools || sig.approx_input_tokens > 4000 {
        return false;
    }
    let sys = sig.system_preview.to_lowercase();
    let combined = format!("{sys}\n{}", sig.last_user_preview.to_lowercase());
    const HINTS: &[&str] = &["generate a short title", "generate a concise title", "conversation title", "summarize the conversation", "compact summary", "title for this chat", "3-5 words title"];
    HINTS.iter().any(|h| sys.contains(h) || (sig.approx_input_tokens <= 1500 && combined.contains(h)))
}

/// Computes the primary target and fallback chain from the requested model,
/// tier map, background guard, multimodal needs and breaker health.
pub fn resolve(cfg: &Config, requested_model: &str, sig: &RequestSignals, guard: Option<&Guard>) -> Result<Plan> {
    let req = clean_requested_model(requested_model, &cfg.antigravity.model_prefix);
    let catalog = build_catalog(cfg);
    if catalog.is_empty() {
        bail!("no enabled providers or models configured");
    }
    let mut primary: Option<ResolvedTarget> = None;

    // 1. Background utility guard
    if cfg.routing.background_guard
        && is_background_utility_request(&req, sig)
        && let Some(mut t) = lookup(&catalog, &cfg.routing.background_model)
    {
        t.reason = "background-guard".into();
        t.effort_override = if cfg.routing.background_effort.is_empty() { "minimal".into() } else { cfg.routing.background_effort.clone() };
        primary = Some(t);
    }
    // 2. Direct lookup by ref, alias or ID
    if primary.is_none()
        && !req.is_empty()
        && let Some(mut t) = lookup(&catalog, &req)
    {
        t.reason = "direct".into();
        primary = Some(t);
    }
    // 2b. Orchestrator placeholder → first orchestrator-role model
    if primary.is_none()
        && cfg.antigravity.unlock_orchestrator
        && is_orchestrator_placeholder(&req)
        && let Some((p, m)) = enabled_models(cfg).find(|(_, m)| m.allows_role("orchestrator"))
    {
        let mut t = target(p, m, "orchestrator-placeholder");
        if m.reasoning {
            t.effort_override = "high".into();
        }
        primary = Some(t);
    }
    // 3. Tier routing
    if primary.is_none() {
        let tier = detect_tier_key(&req);
        if !tier.is_empty()
            && let Some(mut t) = cfg.routing.tier_map.get(tier).filter(|m| !m.is_empty()).and_then(|m| lookup(&catalog, m))
        {
            t.reason = format!("tier:{tier}");
            primary = Some(t);
        }
    }
    // 4. Default route, else first enabled model
    if primary.is_none() {
        primary = match lookup(&catalog, &cfg.routing.default_model) {
            Some(mut t) => {
                t.reason = "default".into();
                Some(t)
            }
            None => enabled_models(cfg).next().map(|(p, m)| target(p, m, "default")),
        };
    }
    let Some(mut primary) = primary else { bail!("could not resolve target model for {requested_model:?}") };

    // 5. Multimodal reroute
    let needs_image = sig.has_image && !primary.model.supports_media("image");
    let needs_video = sig.has_video && !primary.model.supports_media("video");
    if cfg.routing.multimodal_auto_route
        && (needs_image || needs_video)
        && let Some(mut mm) = lookup(&catalog, &cfg.routing.multimodal_model)
        && (!sig.has_image || mm.model.supports_media("image"))
        && (!sig.has_video || mm.model.supports_media("video"))
    {
        mm.reason = "multimodal-reroute".into();
        primary = mm;
    }

    // 6. Fallbacks
    let mut fallbacks = vec![];
    if cfg.routing.fallback_enabled {
        let media_ok = |m: &ModelConfig| !(sig.has_video && !m.supports_media("video")) && !(sig.has_image && !m.supports_media("image"));
        let mut seen: HashSet<String> = HashSet::from([primary.reference.clone()]);
        for r in &cfg.routing.fallback_order {
            if let Some(mut t) = lookup(&catalog, r) {
                if seen.contains(&t.reference) || !media_ok(&t.model) {
                    continue;
                }
                seen.insert(t.reference.clone());
                t.reason = "fallback".into();
                fallbacks.push(t);
            }
        }
        for (p, m) in enabled_models(cfg) {
            let r = format!("{}/{}", p.id, m.id);
            if seen.contains(&r) || !media_ok(m) {
                continue;
            }
            seen.insert(r);
            fallbacks.push(target(p, m, "fallback"));
        }
    }

    // Promote the first healthy fallback when the primary's breaker is open.
    if let Some(g) = guard
        && !g.allow_provider(&primary.provider.id)
        && !fallbacks.is_empty()
        && let Some(i) = fallbacks.iter().position(|fb| g.allow_provider(&fb.provider.id))
    {
        let mut fb = fallbacks.remove(i);
        fb.reason = "breaker-failover".into();
        let old = std::mem::replace(&mut primary, fb);
        fallbacks.push(old);
    }
    Ok(Plan { primary, fallbacks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::*;

    fn model(id: &str, inputs: &[&str]) -> ModelConfig {
        ModelConfig { id: id.into(), alias: id.to_lowercase(), enabled: true, inputs: inputs.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    fn cfg() -> Config {
        let mut c = Config::default();
        c.providers.push(ProviderConfig { id: "mm".into(), enabled: true, models: vec![model("Fast-Flash", &["text"]), model("Big-Pro", &["text", "image"])], ..Default::default() });
        c.providers.push(ProviderConfig { id: "oai".into(), enabled: true, models: vec![model("gpt-6-luna", &["text", "image"])], ..Default::default() });
        auto_configure_smart_routing(&mut c);
        c
    }

    #[test]
    fn direct_tier_default_and_background() {
        let c = cfg();
        let sig = RequestSignals::default();
        assert_eq!(resolve(&c, "models/gpt-6-luna", &sig, None).unwrap().primary.reason, "direct");
        let p = resolve(&c, "gemini-3-pro-preview", &sig, None).unwrap();
        assert_eq!((p.primary.reason.as_str(), p.primary.reference.as_str()), ("tier:pro", "mm/Big-Pro"));
        assert_eq!(resolve(&c, "unknown", &sig, None).unwrap().primary.reason, "default");
        let bg = resolve(&c, "gemini-2.5-flash-lite", &sig, None).unwrap();
        assert_eq!((bg.primary.reason.as_str(), bg.primary.effort_override.as_str()), ("background-guard", "minimal"));
        let title = RequestSignals { system_preview: "Generate a short title for this".into(), approx_input_tokens: 50, ..Default::default() };
        assert_eq!(resolve(&c, "gpt-6-luna", &title, None).unwrap().primary.reason, "background-guard");
        let tools = RequestSignals { has_tools: true, ..title };
        assert_eq!(resolve(&c, "gpt-6-luna", &tools, None).unwrap().primary.reason, "direct");
    }

    #[test]
    fn multimodal_reroute_and_fallback_filtering() {
        let c = cfg();
        let sig = RequestSignals { has_image: true, ..Default::default() };
        let p = resolve(&c, "fast-flash", &sig, None).unwrap();
        assert_eq!(p.primary.reason, "multimodal-reroute");
        assert!(p.fallbacks.iter().all(|f| f.model.supports_media("image")));
        assert!(!p.fallbacks.iter().any(|f| f.reference == p.primary.reference));
    }

    #[test]
    fn orchestrator_placeholder_and_breaker_failover() {
        let mut c = cfg();
        c.antigravity.unlock_orchestrator = true;
        c.providers[0].models[0].roles = vec!["executor".into()];
        c.providers[0].models[1].reasoning = true;
        let p = resolve(&c, "gemini-pro-orchestrator", &RequestSignals::default(), None).unwrap();
        // tier matching "-pro" comes after the placeholder check
        assert_eq!((p.primary.reason.as_str(), p.primary.reference.as_str()), ("orchestrator-placeholder", "mm/Big-Pro"));
        assert_eq!(p.primary.effort_override, "high");

        let g = Guard::new(GuardrailConfig { breaker_failure_limit: 1, ..Default::default() });
        g.record_failure("oai", "boom");
        let p = resolve(&c, "gpt-6-luna", &RequestSignals::default(), Some(&g)).unwrap();
        assert_eq!(p.primary.reason, "breaker-failover");
        assert_eq!(p.fallbacks.last().unwrap().reference, "oai/gpt-6-luna");
    }

    #[test]
    fn no_models_is_error() {
        assert!(resolve(&Config::default(), "x", &RequestSignals::default(), None).is_err());
    }
}
