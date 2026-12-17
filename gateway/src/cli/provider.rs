//! add-provider, detect-local, test-tools.

use super::{ConfigArg, gateway_client, print_json};
use crate::antigravity::{self, SyncStatus};
use crate::auth;
use crate::config::{self, Config, ModelConfig, ProviderConfig, SecretString, ThinkingConfig};
use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

pub(crate) struct Preset {
    pub key: &'static str,
    pub id: &'static str,
    pub name: &'static str,
    pub api: &'static str,
    pub auth: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub reasoning: bool,
    pub context_window: i64,
    pub max_tokens: i64,
}

#[allow(clippy::too_many_arguments, reason = "positional table rows keep the preset list readable")]
const fn preset(
    key: &'static str,
    id: &'static str,
    name: &'static str,
    api: &'static str,
    auth: &'static str,
    base_url: &'static str,
    default_model: &'static str,
    reasoning: bool,
    context_window: i64,
    max_tokens: i64,
) -> Preset {
    Preset { key, id, name, api, auth, base_url, default_model, reasoning, context_window, max_tokens }
}

pub(crate) const PRESETS: &[Preset] = &[
    preset("anthropic", "anthropic", "Anthropic", "anthropic-messages", "apiKey", "https://api.anthropic.com", "claude-sonnet-4-5", true, 200_000, 64_000),
    preset("openai", "openai", "OpenAI", "openai-compatible", "bearer", "https://api.openai.com/v1", "gpt-4.1", false, 1_000_000, 32_768),
    preset("openai-responses", "openai-responses", "OpenAI Responses", "openai-responses", "bearer", "https://api.openai.com/v1", "gpt-5.4", true, 400_000, 128_000),
    preset("openrouter", "openrouter", "OpenRouter", "openai-compatible", "bearer", "https://openrouter.ai/api/v1", "anthropic/claude-sonnet-4.5", true, 200_000, 32_768),
    preset("deepseek", "deepseek", "DeepSeek", "openai-compatible", "bearer", "https://api.deepseek.com/v1", "deepseek-chat", false, 128_000, 8_192),
    preset("deepseek-v4", "deepseek-v4", "DeepSeek V4", "openai-compatible", "bearer", "https://api.deepseek.com/v1", "deepseek-flash", true, 1_000_000, 65_536),
    preset("groq", "groq", "Groq", "openai-compatible", "bearer", "https://api.groq.com/openai/v1", "llama-3.3-70b-versatile", false, 128_000, 32_768),
    preset("together", "together", "Together AI", "openai-compatible", "bearer", "https://api.together.xyz/v1", "meta-llama/Llama-3.3-70B-Instruct-Turbo", false, 128_000, 16_384),
    preset("fireworks", "fireworks", "Fireworks AI", "openai-compatible", "bearer", "https://api.fireworks.ai/inference/v1", "accounts/fireworks/models/deepseek-v3", false, 128_000, 16_384),
    preset("gemini", "gemini-api", "Google AI Studio", "openai-compatible", "bearer", "https://generativelanguage.googleapis.com/v1beta/openai", "gemini-2.5-pro", true, 1_000_000, 65_536),
    preset("qwen", "qwen", "Qwen / DashScope", "openai-compatible", "bearer", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "qwen-max", true, 128_000, 32_768),
    preset("zai", "zai", "Z.ai / GLM", "openai-compatible", "bearer", "https://api.z.ai/api/paas/v4", "glm-5.3", true, 200_000, 32_768),
    preset("kimi", "kimi", "Moonshot / Kimi", "openai-compatible", "bearer", "https://api.moonshot.ai/v1", "kimi-k2.5", true, 256_000, 32_768),
    preset("ollama", "ollama", "Ollama (Local)", "openai-compatible", "none", "http://127.0.0.1:11434/v1", "llama3.3", false, 128_000, 16_384),
    preset("lmstudio", "lmstudio", "LM Studio (Local)", "openai-compatible", "none", "http://127.0.0.1:1234/v1", "local-model", false, 128_000, 16_384),
    preset("chatgpt", "chatgpt", "ChatGPT Subscription", "openai-responses", "chatgpt-oauth", auth::DEFAULT_SIWC_RESOURCE_URL, "gpt-5.4", true, 400_000, 128_000),
];

pub(crate) fn find_preset(key: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.key == key)
}

#[derive(Args)]
pub(crate) struct AddProviderArgs {
    #[command(flatten)]
    config: ConfigArg,
    /// Preset name (anthropic, openai, openai-responses, openrouter, deepseek, groq, ollama, lmstudio, chatgpt, ...)
    #[arg(long)]
    preset: Option<String>,
    /// Provider ID
    #[arg(long)]
    id: Option<String>,
    /// Display name
    #[arg(long)]
    name: Option<String>,
    /// API dialect: anthropic-messages | openai-compatible | openai-responses
    #[arg(long)]
    api: Option<String>,
    /// Auth type: apiKey | bearer | none | chatgpt-oauth
    #[arg(long)]
    auth: Option<String>,
    /// Provider base URL
    #[arg(long)]
    base_url: Option<String>,
    /// API key literal (prefer --api-key-env when scripting)
    #[arg(long)]
    api_key: Option<String>,
    /// Environment variable name holding the API key
    #[arg(long)]
    api_key_env: Option<String>,
    /// Model ID to add (comma-separated for multiple)
    #[arg(long)]
    model: Option<String>,
    /// Optional model alias (single model only)
    #[arg(long)]
    alias: Option<String>,
    /// Context window tokens
    #[arg(long = "context")]
    context_window: Option<i64>,
    /// Max output tokens
    #[arg(long)]
    max_tokens: Option<i64>,
    /// Comma-separated roles: orchestrator,executor (default: both)
    #[arg(long)]
    roles: Option<String>,
    /// Apply Antigravity sync after saving
    #[arg(long)]
    sync: bool,
    /// Emit JSON output
    #[arg(long)]
    json: bool,
}

fn opt(v: &Option<String>) -> &str {
    v.as_deref().map(str::trim).unwrap_or("")
}

fn first<'a>(vals: &[&'a str]) -> &'a str {
    vals.iter().copied().find(|v| !v.is_empty()).unwrap_or("")
}

fn alias_of(id: &str) -> String {
    id.to_lowercase().replace('/', "-")
}

pub(crate) fn cmd_add_provider(a: AddProviderArgs) -> Result<()> {
    let key = opt(&a.preset).to_lowercase();
    let p = if key.is_empty() { None } else { Some(find_preset(&key).ok_or_else(|| anyhow!("unknown preset {key:?} (try: {})", PRESETS.iter().map(|p| p.key).collect::<Vec<_>>().join(", ")))?) };
    let pv = |f: fn(&Preset) -> &'static str| p.map(f).unwrap_or("");

    let id = first(&[opt(&a.id), pv(|p| p.id)]).to_string();
    if id.is_empty() {
        bail!("--id or --preset is required");
    }
    let name = first(&[opt(&a.name), pv(|p| p.name), &id]).to_string();
    let api = if opt(&a.api).is_empty() { first(&[pv(|p| p.api), "openai-compatible"]).to_string() } else { config::normalize_api_type(opt(&a.api)) };
    let auth_type = first(&[opt(&a.auth), pv(|p| p.auth), if api == "anthropic-messages" { "apiKey" } else { "bearer" }]).to_string();
    let base_url = first(&[opt(&a.base_url), pv(|p| p.base_url)]).to_string();

    let mut api_key = a.api_key.clone().unwrap_or_default();
    if api_key.is_empty() && !opt(&a.api_key_env).is_empty() {
        let env_name = opt(&a.api_key_env);
        api_key = std::env::var(env_name).unwrap_or_default();
        if api_key.is_empty() {
            bail!("environment variable {env_name:?} is unset or empty");
        }
    }
    let roles: Vec<String> = opt(&a.roles).split(',').map(|r| r.trim().to_lowercase()).filter(|r| !r.is_empty()).collect();
    let model_raw = first(&[opt(&a.model), pv(|p| p.default_model)]).to_string();
    if model_raw.is_empty() {
        bail!("--model is required when not using a preset");
    }
    let explicit_ctx = a.context_window.filter(|v| *v > 0);
    let ctx = explicit_ctx.or(p.map(|p| p.context_window)).filter(|v| *v > 0).unwrap_or(200_000);
    let max_out = a.max_tokens.filter(|v| *v > 0).or(p.map(|p| p.max_tokens)).filter(|v| *v > 0).unwrap_or(32_768);
    let reasoning = p.is_some_and(|p| p.reasoning) || api == "anthropic-messages" || api == "openai-responses";

    let ids: Vec<&str> = model_raw.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut models: Vec<ModelConfig> = ids
        .iter()
        .map(|mid| {
            // Known subscription models (e.g. GPT-6.3-Astra) bring their own
            // context window and effort levels; --context still wins.
            let known = auth::known_model(mid);
            let reasoning = reasoning || known.is_some();
            ModelConfig {
                id: mid.to_string(),
                alias: if ids.len() == 1 && !opt(&a.alias).is_empty() { opt(&a.alias).to_string() } else { alias_of(mid) },
                name: mid.to_string(),
                enabled: true,
                inputs: vec!["text".into()],
                reasoning,
                thinking: match known {
                    Some(k) => {
                        ThinkingConfig { mode: "anthropic-adaptive".into(), efforts: k.efforts.iter().map(|e| e.to_string()).collect(), default_level: k.default_effort.into(), ..Default::default() }
                    }
                    None if reasoning => {
                        ThinkingConfig { mode: "anthropic-adaptive".into(), efforts: vec!["low".into(), "medium".into(), "high".into()], default_level: "high".into(), ..Default::default() }
                    }
                    None => ThinkingConfig::default(),
                },
                context_window: explicit_ctx.or(known.map(|k| k.context_window)).unwrap_or(ctx),
                max_tokens: max_out,
                default_max_out: max_out.min(16_384),
                supports_tools: true,
                roles: roles.clone(),
                ..Default::default()
            }
        })
        .collect();

    let store = a.config.open()?;
    let mut cfg = store.get();
    let source = if auth_type == "none" && base_url.contains("127.0.0.1") {
        "local"
    } else if auth_type == "chatgpt-oauth" {
        "chatgpt"
    } else {
        "manual"
    };
    dedupe_provider_aliases(&cfg, &id, &id, &mut models);
    let n_models = models.len();
    let mut prov =
        ProviderConfig { id: id.clone(), name, enabled: true, api: api.clone(), base_url, auth_type, api_key: SecretString::new(&api_key), source: source.into(), models, ..Default::default() };
    if let Some(old) = cfg.providers.iter_mut().find(|p| p.id == id) {
        if prov.api_key.is_empty() {
            prov.api_key = old.api_key.clone();
        }
        if prov.custom_headers.is_empty() {
            prov.custom_headers = old.custom_headers.clone();
        }
        if prov.account_id.is_empty() {
            prov.account_id = old.account_id.clone();
        }
        let mut merged = old.models.clone();
        for nm in prov.models.drain(..) {
            match merged.iter_mut().find(|m| m.id == nm.id) {
                Some(m) => *m = nm,
                None => merged.push(nm),
            }
        }
        prov.models = merged;
        *old = prov;
    } else {
        cfg.providers.push(prov);
    }
    store.save(cfg)?;

    let sync_st = if a.sync { Some(antigravity::apply_sync(&store.get())?) } else { None };
    if a.json {
        let mut out = json!({"ok": true, "providerId": id, "models": n_models, "configPath": store.path()});
        if let Some(st) = &sync_st {
            out["antigravity"] = json!(st);
        }
        print_json(&out);
        return Ok(());
    }
    println!("✓ Saved provider {id:?} ({api}, {n_models} model(s)) to {}", store.path().display());
    if let Some(st) = &sync_st {
        println!("✓ Synced {} model(s) to Antigravity", st.synced_keys.len());
    }
    Ok(())
}

/// Renames aliases that collide with other providers' aliases: first
/// `<prefix>-<alias>`, then `<alias>-2`, `<alias>-3`, ...
pub(crate) fn dedupe_provider_aliases(cfg: &Config, exclude_provider: &str, prefix: &str, models: &mut [ModelConfig]) {
    let key = |m: &ModelConfig| if m.alias.trim().is_empty() { m.id.to_lowercase() } else { m.alias.trim().to_string() };
    let mut used: HashSet<String> = cfg.providers.iter().filter(|p| p.id != exclude_provider).flat_map(|p| p.models.iter().map(key)).collect();
    for m in models.iter_mut() {
        let mut a = key(m);
        if used.contains(&a) {
            let mut cand = a.clone();
            if !prefix.is_empty() && !cand.starts_with(&format!("{prefix}-")) {
                cand = format!("{}-{a}", prefix.to_lowercase());
            }
            let mut n = 2;
            while used.contains(&cand) {
                cand = format!("{a}-{n}");
                n += 1;
            }
            a = cand;
        }
        used.insert(a.clone());
        m.alias = a;
    }
}

#[derive(Args)]
pub(crate) struct DetectLocalArgs {
    #[command(flatten)]
    config: ConfigArg,
    /// Add detected runtimes and models to the vault
    #[arg(long)]
    add: bool,
    /// Apply Antigravity sync after adding
    #[arg(long)]
    sync: bool,
    /// Emit JSON output
    #[arg(long)]
    json: bool,
}

pub(crate) async fn cmd_detect_local(a: DetectLocalArgs) -> Result<()> {
    let found = crate::server::probe_local_runtimes().await;
    let mut added = 0;
    if a.add && !found.is_empty() {
        let store = a.config.open()?;
        let mut cfg = store.get();
        for rt in found.iter().filter(|rt| !rt.models.is_empty()) {
            let mut models: Vec<ModelConfig> = rt
                .models
                .iter()
                .map(|mid| ModelConfig {
                    id: mid.clone(),
                    alias: mid.to_lowercase().replace(':', "-"),
                    name: mid.clone(),
                    enabled: true,
                    inputs: vec!["text".into()],
                    context_window: 128_000,
                    max_tokens: 16_384,
                    default_max_out: 8_192,
                    supports_tools: true,
                    ..Default::default()
                })
                .collect();
            dedupe_provider_aliases(&cfg, &rt.id, &rt.id, &mut models);
            let prov = ProviderConfig {
                id: rt.id.clone(),
                name: rt.name.clone(),
                enabled: true,
                api: rt.api.clone(),
                base_url: rt.base_url.clone(),
                auth_type: "none".into(),
                source: "local".into(),
                models,
                ..Default::default()
            };
            match cfg.providers.iter_mut().find(|p| p.id == rt.id) {
                Some(p) => *p = prov,
                None => cfg.providers.push(prov),
            }
            added += 1;
        }
        store.save(cfg)?;
        if a.sync {
            antigravity::apply_sync(&store.get())?;
        }
    }
    if a.json {
        print_json(&json!({"ok": true, "runtimes": found, "added": added}));
        return Ok(());
    }
    if found.is_empty() {
        println!("No local LLM runtimes detected (checked Ollama :11434, LM Studio :1234, vLLM :8000, llama.cpp :8080).");
        return Ok(());
    }
    for rt in &found {
        println!("✓ {} at {} ({} model(s): {})", rt.name, rt.base_url, rt.models.len(), rt.models.join(", "));
    }
    if added > 0 {
        println!("Added/updated {added} local runtime(s) in vault.");
    }
    Ok(())
}

#[derive(Args)]
pub(crate) struct TestToolsArgs {
    #[command(flatten)]
    config: ConfigArg,
    /// Provider ID
    #[arg(long)]
    provider: Option<String>,
    /// Model ID (defaults to the provider's first model)
    #[arg(long)]
    model: Option<String>,
    /// Emit JSON output
    #[arg(long)]
    json: bool,
}

pub(crate) async fn cmd_test_tools(a: TestToolsArgs) -> Result<()> {
    let provider = opt(&a.provider);
    if provider.is_empty() {
        bail!("--provider is required");
    }
    let base = antigravity::endpoint_base(&a.config.open()?.get());
    let resp = gateway_client(Duration::from_secs(30))
        .post(format!("{base}/api/v1/providers/test-tools"))
        .json(&json!({"providerId": provider, "modelId": opt(&a.model)}))
        .send()
        .await
        .with_context(|| format!("gateway offline at {base} (start with `liftgate serve`)"))?;
    let raw = resp.text().await?;
    if a.json {
        println!("{raw}");
        return Ok(());
    }
    let out: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    if out["ok"].as_bool().unwrap_or(false) {
        let s = |k: &str| out[k].as_str().map(String::from).unwrap_or_else(|| out[k].to_string());
        println!("✓ Tool-calling probe passed for {}/{} ({}ms, called {})", s("providerId"), s("modelId"), out["latencyMs"], s("toolName"));
        return Ok(());
    }
    bail!("tool-calling probe failed: {}", out["error"].as_str().unwrap_or(&raw))
}

/// Used by `chatgpt models --add`.
pub(crate) fn sync_if(sync: bool, store: &config::Store) -> Result<Option<SyncStatus>> {
    if sync { Ok(Some(antigravity::apply_sync(&store.get())?)) } else { Ok(None) }
}
