//! CloudCode (`/v1internal`) and AICode passthrough, with Liftgate model and
//! orchestrator-role injection into the catalog/experiment responses.

use super::*;
use crate::config::{Config, ModelConfig, ProviderConfig};
use crate::protocol;
use futures_util::StreamExt;
use parking_lot::RwLock;
use serde_json::Map;
use std::io::Read;

pub(crate) const CLOUD_CODE_DAILY: &str = "https://daily-cloudcode-pa.googleapis.com";
pub(crate) const CLOUD_CODE_PROD: &str = "https://cloudcode-pa.googleapis.com";
pub(crate) const AI_CODE_DEFAULT: &str = "https://aicode.googleapis.com";

pub struct CloudCodeClient {
    inner: RwLock<CcInner>,
}

struct CcInner {
    preferred: String,
    override_url: String,
    ai_code_override: String,
}

impl CloudCodeClient {
    pub fn new() -> Self {
        Self { inner: RwLock::new(CcInner { preferred: CLOUD_CODE_DAILY.into(), override_url: String::new(), ai_code_override: String::new() }) }
    }

    #[cfg(test)]
    pub(crate) fn set_overrides(&self, cloud: &str, ai: &str) {
        let mut g = self.inner.write();
        g.override_url = cloud.into();
        g.ai_code_override = ai.into();
    }

    fn ai_code_upstreams(&self) -> Vec<String> {
        let g = self.inner.read();
        if !g.ai_code_override.is_empty() {
            return vec![g.ai_code_override.trim_end_matches('/').into()];
        }
        vec![AI_CODE_DEFAULT.into()]
    }

    pub(crate) fn upstreams(&self) -> Vec<String> {
        let g = self.inner.read();
        if !g.override_url.is_empty() {
            return vec![g.override_url.trim_end_matches('/').into()];
        }
        if g.preferred == CLOUD_CODE_PROD { vec![CLOUD_CODE_PROD.into(), CLOUD_CODE_DAILY.into()] } else { vec![CLOUD_CODE_DAILY.into(), CLOUD_CODE_PROD.into()] }
    }

    fn set_preferred(&self, u: &str) {
        let mut g = self.inner.write();
        if g.override_url.is_empty() {
            g.preferred = u.into();
        }
    }
}

pub(crate) fn is_cloud_code_path(path: &str) -> bool {
    path.starts_with("/v1internal:") || path.starts_with("/v1internal/")
}

pub(crate) fn is_ai_code_path(path: &str) -> bool {
    ["/v1alpha:", "/v1alpha/", "/v1beta:", "/v1main:", "/v1main/"].iter().any(|p| path.starts_with(p))
}

fn is_generation_request(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    if method != Method::POST || (!is_cloud_code_path(path) && !is_ai_code_path(path)) {
        return false;
    }
    let ct = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if ct != "application/json" {
        return false;
    }
    [":generateContent", ":streamGenerateContent", ":countTokens"].iter().any(|a| path.ends_with(a))
}

/// Strips only signatures this proxy itself encoded. Every parse or
/// decompression failure fails open and keeps the input unchanged.
/// Returns (body, stripped_gzip_encoding, modified).
pub(crate) fn sanitize_request_body(raw: &[u8], content_encoding: &str) -> (Vec<u8>, bool, bool) {
    let is_gzip = content_encoding.trim().eq_ignore_ascii_case("gzip");
    let has = |n: &[u8]| raw.windows(n.len()).any(|w| w == n);
    if !is_gzip && !has(b"thoughtSignature") && !has(b"thought_signature") {
        return (raw.to_vec(), false, false);
    }
    let decoded = if is_gzip {
        const MAX: u64 = 32 << 20;
        let mut out = vec![];
        let gz = flate2::read::GzDecoder::new(raw);
        if gz.take(MAX + 1).read_to_end(&mut out).is_err() || out.len() as u64 > MAX {
            return (raw.to_vec(), false, false);
        }
        out
    } else {
        raw.to_vec()
    };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&decoded) else {
        return (raw.to_vec(), false, false);
    };
    if !sanitize_value(&mut doc) {
        return (raw.to_vec(), false, false);
    }
    match serde_json::to_vec(&doc) {
        Ok(out) => (out, is_gzip, true),
        Err(_) => (raw.to_vec(), false, false),
    }
}

fn sanitize_value(v: &mut Value) -> bool {
    let mut modified = false;
    match v {
        Value::Object(node) => {
            for child in node.values_mut() {
                modified |= sanitize_value(child);
            }
            for key in ["thoughtSignature", "thought_signature"] {
                let synthetic = node.get(key).and_then(Value::as_str).is_some_and(protocol::is_liftgate_synthetic_thought_signature);
                if !synthetic {
                    continue;
                }
                if node.contains_key("functionCall") || node.contains_key("function_call") {
                    node.insert(key.into(), Value::String(protocol::PLACEHOLDER_THOUGHT_SIGNATURE.into()));
                } else {
                    node.remove(key);
                }
                modified = true;
            }
        }
        Value::Array(a) => {
            for child in a {
                modified |= sanitize_value(child);
            }
        }
        _ => {}
    }
    modified
}

type Mutator = fn(&mut Map<String, Value>, &Config);

pub(super) async fn handle_cloud_code(s: Shared, req: Request) -> Response {
    let ups = s.cloud_code.upstreams();
    if req.method() == Method::POST {
        match req.uri().path() {
            "/v1internal:fetchAvailableModels" => return proxy_and_mutate(&s, req, ups, true, inject_models_into_catalog).await,
            "/v1internal:listExperiments" => return proxy_and_mutate(&s, req, ups, true, inject_roles_into_experiments).await,
            _ => {}
        }
    }
    passthrough(&s, req, ups, true).await
}

pub(super) async fn handle_ai_code(s: Shared, req: Request) -> Response {
    let ups = s.cloud_code.ai_code_upstreams();
    if req.method() == Method::GET && req.uri().path().ends_with(":fetchConfig") {
        return proxy_and_mutate(&s, req, ups, false, inject_roles_into_ai_code_config).await;
    }
    passthrough(&s, req, ups, false).await
}

const HOP_REQ: &[&str] = &["host", "connection", "content-length", "transfer-encoding"];
const HOP_RESP: &[&str] = &["connection", "content-length", "transfer-encoding"];

fn forward_headers(src: &HeaderMap, preserve_encoding: bool, drop_content_encoding: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (k, v) in src {
        let lk = k.as_str();
        if HOP_REQ.contains(&lk) || (!preserve_encoding && lk == "accept-encoding") || (drop_content_encoding && lk == "content-encoding") {
            continue;
        }
        out.append(k.clone(), v.clone());
    }
    out
}

fn response_headers(src: &HeaderMap, strip_encoding: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (k, v) in src {
        let lk = k.as_str();
        if HOP_RESP.contains(&lk) || (strip_encoding && lk == "content-encoding") {
            continue;
        }
        out.append(k.clone(), v.clone());
    }
    out
}

/// Tries each upstream in order; falls through on network errors and on
/// 401/403/404/5xx from all but the last host. Returns (response, base).
async fn do_upstream(s: &AppState, method: &Method, path_query: &str, headers: HeaderMap, body: bytes::Bytes, upstreams: &[String]) -> anyhow::Result<(reqwest::Response, String)> {
    let mut last: Option<(reqwest::Response, String)> = None;
    let mut last_err = None;
    for (idx, base) in upstreams.iter().enumerate() {
        let mut rb = s.http.request(method.clone(), format!("{base}{path_query}")).headers(headers.clone());
        if !body.is_empty() {
            rb = rb.body(body.clone());
        }
        match s.send(rb).await {
            Err(e) => last_err = Some(e),
            Ok(resp) => {
                let st = resp.status().as_u16();
                if idx < upstreams.len() - 1 && (st == 401 || st == 403 || st == 404 || st >= 500) {
                    last = Some((resp, base.clone()));
                    continue;
                }
                return Ok((resp, base.clone()));
            }
        }
    }
    if let Some(l) = last {
        return Ok(l);
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no upstream configured")))
}

fn path_query(req: &Request) -> String {
    req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| req.uri().path().to_string())
}

async fn proxy_and_mutate(s: &Shared, req: Request, upstreams: Vec<String>, track: bool, mutate: Mutator) -> Response {
    let (parts, body) = req.into_parts();
    let pq = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
    let Ok(body) = axum::body::to_bytes(body, 4 << 20).await else {
        return err_json(StatusCode::BAD_REQUEST, "failed to read request");
    };
    // The JSON body must be decoded here, so never ask for compression we
    // would have to undo beyond gzip.
    let headers = forward_headers(&parts.headers, false, false);
    let (resp, used) = match do_upstream(s, &parts.method, &pq, headers, body, &upstreams).await {
        Ok(r) => r,
        Err(e) => return err_json(StatusCode::BAD_GATEWAY, format!("upstream error: {e:#}")),
    };
    let status = resp.status();
    if status != reqwest::StatusCode::OK {
        let h = response_headers(resp.headers(), false);
        let b = resp.bytes().await.unwrap_or_default();
        let mut out = Response::new(Body::from(b));
        *out.status_mut() = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        *out.headers_mut() = h;
        return out;
    }
    if track {
        s.cloud_code.set_preferred(&used);
    }
    let resp_headers = resp.headers().clone();
    let raw = match read_possibly_gzipped(resp).await {
        Ok(b) => b,
        Err(_) => return err_json(StatusCode::BAD_GATEWAY, "failed to read upstream response"),
    };
    let mut h = response_headers(&resp_headers, true);
    let Ok(Value::Object(mut doc)) = serde_json::from_slice::<Value>(&raw) else {
        let mut out = Response::new(Body::from(raw));
        *out.headers_mut() = h;
        return out;
    };
    mutate(&mut doc, &s.store.get());
    let Ok(out_bytes) = serde_json::to_vec(&doc) else {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "failed to encode modified upstream response");
    };
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let mut out = Response::new(Body::from(out_bytes));
    *out.headers_mut() = h;
    out
}

async fn read_possibly_gzipped(resp: reqwest::Response) -> anyhow::Result<Vec<u8>> {
    const MAX: usize = 16 << 20;
    let gz = resp.headers().get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("gzip"));
    let mut raw = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(c) = stream.next().await {
        raw.extend_from_slice(&c?);
        if raw.len() > 64 << 20 {
            anyhow::bail!("upstream response too large");
        }
    }
    let out = if gz {
        let mut out = vec![];
        flate2::read::GzDecoder::new(&raw[..]).take(MAX as u64 + 1).read_to_end(&mut out)?;
        out
    } else {
        raw
    };
    if out.len() > MAX {
        anyhow::bail!("upstream response exceeded {MAX} bytes");
    }
    Ok(out)
}

async fn passthrough(s: &Shared, req: Request, upstreams: Vec<String>, track: bool) -> Response {
    let pq = path_query(&req);
    let (parts, body) = req.into_parts();
    let Ok(body) = axum::body::to_bytes(body, 32 << 20).await else {
        return err_json(StatusCode::BAD_REQUEST, "failed to read request");
    };
    let mut body = body;
    let mut drop_ce = false;
    if is_generation_request(&parts.method, parts.uri.path(), &parts.headers) {
        let ce = parts.headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()).unwrap_or("");
        let (out, stripped, modified) = sanitize_request_body(&body, ce);
        if modified {
            body = out.into();
        }
        drop_ce = stripped;
    }
    let headers = forward_headers(&parts.headers, true, drop_ce);
    let (resp, used) = match do_upstream(s, &parts.method, &pq, headers, body, &upstreams).await {
        Ok(r) => r,
        Err(e) => return err_json(StatusCode::BAD_GATEWAY, format!("upstream error: {e:#}")),
    };
    if track && resp.status().as_u16() < 400 {
        s.cloud_code.set_preferred(&used);
    }
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let h = response_headers(resp.headers(), false);
    // Stream through chunk by chunk so SSE generations are not buffered.
    let mut out = Response::new(Body::from_stream(resp.bytes_stream()));
    *out.status_mut() = status;
    *out.headers_mut() = h;
    out
}

// ---------------------------------------------------------------------------
// Catalog injection

pub(crate) fn model_alias(m: &ModelConfig) -> String {
    if m.alias.is_empty() { m.id.to_lowercase() } else { m.alias.clone() }
}

#[derive(Clone)]
struct LevelSpec {
    suffix: &'static str,
    display: &'static str,
    num: i64,
}

const LOW: LevelSpec = LevelSpec { suffix: "low", display: "Low", num: 1 };
const MEDIUM: LevelSpec = LevelSpec { suffix: "medium", display: "Medium", num: 2 };
const HIGH: LevelSpec = LevelSpec { suffix: "high", display: "High", num: 3 };
const XHIGH: LevelSpec = LevelSpec { suffix: "xhigh", display: "Extra", num: 4 };
// Antigravity only knows thinkingLevel 1-4; the effort itself travels in the
// "@suffix" of modelUrl, so levels above xhigh reuse 4. ChatGPT's "ultra" and
// "persistent" are Codex client modes sent upstream as "max", so they get no
// picker entry of their own (it would repeat Max and use up a catalog slot).
const MAX: LevelSpec = LevelSpec { suffix: "max", display: "Max", num: 4 };

fn pick_display_levels(m: &ModelConfig) -> Vec<LevelSpec> {
    if !m.reasoning || m.thinking.mode.eq_ignore_ascii_case("off") {
        return vec![];
    }
    if m.thinking.efforts.is_empty() {
        return vec![LOW, HIGH];
    }
    let supported: HashSet<String> = m.thinking.efforts.iter().map(|e| e.trim().to_lowercase()).collect();
    let out: Vec<LevelSpec> = [LOW, MEDIUM, HIGH, XHIGH, MAX].into_iter().filter(|s| supported.contains(s.suffix)).collect();
    if out.is_empty() { vec![HIGH] } else { out }
}

use std::collections::HashSet;

fn default_level_num(m: &ModelConfig) -> i64 {
    match m.thinking.default_level.to_lowercase().as_str() {
        "minimal" | "low" => 1,
        "medium" => 2,
        "xhigh" | "max" | "ultra" | "persistent" => 4,
        _ => 3,
    }
}

fn default_suffix(m: &ModelConfig) -> String {
    let d = m.thinking.default_level.trim().to_lowercase();
    if d.is_empty() { "high".into() } else { d }
}

pub(crate) fn build_catalog_entry(slot: &str, p: &ProviderConfig, m: &ModelConfig, cfg: &Config, display: &str, effort_suffix: &str, level: i64) -> Map<String, Value> {
    let img = m.supports_media("image") || cfg.routing.multimodal_auto_route;
    let vid = m.supports_media("video") || cfg.routing.multimodal_auto_route;
    let mut mimes = Map::new();
    mimes.insert("text/plain".into(), Value::Bool(true));
    if img {
        for t in ["image/png", "image/jpeg", "image/webp", "image/gif"] {
            mimes.insert(t.into(), Value::Bool(true));
        }
    }
    if vid {
        mimes.insert("video/mp4".into(), Value::Bool(true));
    }
    const HOST_OUTPUT_RESERVE: i64 = 40000;
    let max_tok = if m.context_window > 0 { m.context_window } else { 200000 };
    let max_out = if m.max_tokens > 0 { m.max_tokens } else { 65536 };
    // Antigravity compacts at maxTokens - max(maxOutputTokens, 40000); pad by
    // that reserve to avoid premature compaction.
    let catalog_max = max_tok + max_out.max(HOST_OUTPUT_RESERVE);
    let mut url = format!("gemini-api://{}", m.id);
    if m.reasoning && !effort_suffix.is_empty() {
        url.push('@');
        url.push_str(effort_suffix);
    }
    let mut e = json!({
        "model": slot,
        "displayName": display,
        "modelUrl": url,
        "maxTokens": catalog_max,
        "maxOutputTokens": max_out,
        "recommended": true,
        "supportsThinking": m.reasoning,
        "supportsThoughtCirculation": m.reasoning,
        "supportsImages": img,
        "supportsVideo": vid,
        "supportsPdf": false,
        "supportedMimeTypes": mimes,
        "apiProvider": "API_PROVIDER_GOOGLE_GEMINI",
        "modelProvider": "MODEL_PROVIDER_GOOGLE",
        "toolFormatterType": "TOOL_FORMATTER_TYPE_NONE",
        "quotaInfo": {"remainingFraction": 1.0},
        "iconDetails": super::icons::catalog_icon_details(p, m),
    });
    let obj = e.as_object_mut().expect("object");
    if m.reasoning {
        obj.insert("thinkingLevel".into(), json!(level));
    }
    std::mem::take(obj)
}

/// Catalog slots Antigravity accepts for extra models: MODEL_PLACEHOLDER_M334..M365.
const FIRST_SLOT: u32 = 334;
const LAST_SLOT: u32 = 365;
const ORCHESTRATOR_KEY: &str = "gemini-pro-orchestrator";

/// Splits `budget` catalog slots between models that each want `wants[i]`
/// (at least 1). Every model gets one slot before any model gets a second,
/// then extra thinking levels are handed out round-robin, so a long model list
/// loses levels evenly instead of dropping the models at the end.
pub(crate) fn share_slots(wants: &[usize], budget: usize) -> Vec<usize> {
    let mut out = vec![0; wants.len()];
    let mut left = budget;
    loop {
        let mut gave = false;
        for (got, &want) in out.iter_mut().zip(wants) {
            if left == 0 {
                return out;
            }
            if *got < want.max(1) {
                *got += 1;
                left -= 1;
                gave = true;
            }
        }
        if !gave {
            return out;
        }
    }
}

/// Keeps `n` of `levels`: the preferred one and those closest to it, in their
/// original order.
fn keep_levels_near(levels: Vec<LevelSpec>, preferred: &str, n: usize) -> Vec<LevelSpec> {
    if levels.len() <= n {
        return levels;
    }
    let center = levels.iter().position(|l| l.suffix == preferred).unwrap_or(0) as isize;
    let mut idx: Vec<usize> = (0..levels.len()).collect();
    idx.sort_by_key(|&i| ((i as isize - center).abs(), i));
    let mut keep: Vec<usize> = idx.into_iter().take(n).collect();
    keep.sort_unstable();
    levels.into_iter().enumerate().filter(|(i, _)| keep.contains(i)).map(|(_, l)| l).collect()
}

fn first_orchestrator_model(cfg: &Config) -> Option<&ModelConfig> {
    cfg.providers.iter().filter(|p| p.enabled).flat_map(|p| p.models.iter()).find(|m| m.enabled && m.allows_role("orchestrator"))
}

/// Injects enabled Liftgate models into Antigravity's FetchAvailableModels
/// response so they appear beside native models in the picker.
/// The level a group selects by default: the model's own default when
/// offered, else High, else the first level.
fn preferred_suffix(m: &ModelConfig, levels: &[LevelSpec]) -> &'static str {
    let want = m.thinking.default_level.trim().to_lowercase();
    levels.iter().find(|l| l.suffix == want).or_else(|| levels.iter().find(|l| l.suffix == "high")).map_or("", |l| l.suffix)
}

/// Thinking levels the model picker cannot show because the enabled models
/// need more than the 32 catalog slots (assuming Antigravity uses none of
/// them): `[{"model": "...", "hidden": ["low", ...]}]`, empty when all fit.
pub(crate) fn picker_hidden_levels(cfg: &Config) -> Vec<Value> {
    let entries: Vec<(&ModelConfig, Vec<LevelSpec>)> =
        cfg.providers.iter().filter(|p| p.enabled).flat_map(|p| p.models.iter().filter(|m| m.enabled)).map(|m| (m, if m.reasoning { pick_display_levels(m) } else { vec![] })).collect();
    let budget = ((LAST_SLOT - FIRST_SLOT + 1) as usize).saturating_sub(usize::from(cfg.antigravity.unlock_orchestrator && first_orchestrator_model(cfg).is_some()));
    let shares = share_slots(&entries.iter().map(|(_, l)| l.len().max(1)).collect::<Vec<_>>(), budget);
    let mut out = vec![];
    for ((m, all), share) in entries.into_iter().zip(shares) {
        let display = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
        if share == 0 {
            out.push(json!({"model": display, "hidden": ["all"]}));
            continue;
        }
        let kept: Vec<&str> = keep_levels_near(all.clone(), preferred_suffix(m, &all), share).iter().map(|l| l.suffix).collect();
        let hidden: Vec<&str> = all.iter().map(|l| l.suffix).filter(|s| !kept.contains(s)).collect();
        if !hidden.is_empty() {
            out.push(json!({"model": display, "hidden": hidden}));
        }
    }
    out
}

pub(crate) fn inject_models_into_catalog(doc: &mut Map<String, Value>, cfg: &Config) {
    if !doc.get("models").is_some_and(Value::is_object) {
        doc.insert("models".into(), Value::Object(Map::new()));
    }
    let used: HashSet<String> = doc["models"].as_object().unwrap().values().filter_map(|v| v.get("model").and_then(Value::as_str)).filter(|s| !s.is_empty()).map(String::from).collect();
    let mut free: std::collections::VecDeque<String> = (FIRST_SLOT..=LAST_SLOT).map(|n| format!("MODEL_PLACEHOLDER_M{n}")).filter(|s| !used.contains(s)).collect();
    let use_grouped = doc.get("groupedModels").and_then(Value::as_object).is_some_and(|g| !g.is_empty());
    let want_orchestrator = cfg.antigravity.unlock_orchestrator && first_orchestrator_model(cfg).is_some() && !doc["models"].as_object().unwrap().contains_key(ORCHESTRATOR_KEY);

    // Every enabled model, with the thinking levels it would like to offer.
    let entries: Vec<(&ProviderConfig, &ModelConfig, Vec<LevelSpec>)> = cfg
        .providers
        .iter()
        .filter(|p| p.enabled)
        .flat_map(|p| p.models.iter().filter(|m| m.enabled).map(move |m| (p, m)))
        .map(|(p, m)| (p, m, if use_grouped && m.reasoning { pick_display_levels(m) } else { vec![] }))
        .collect();
    let budget = free.len().saturating_sub(usize::from(want_orchestrator));
    let shares = share_slots(&entries.iter().map(|(_, _, l)| l.len().max(1)).collect::<Vec<_>>(), budget);

    let mut new_models: Vec<(String, Map<String, Value>)> = vec![];
    let mut new_groups: Vec<(String, Value)> = vec![];
    let mut added: Vec<String> = vec![];

    for ((p, m, all_levels), share) in entries.into_iter().zip(shares) {
        if share == 0 {
            continue;
        }
        let display = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
        let base_key = format!("liftgate/{}", model_alias(m));
        let preferred = preferred_suffix(m, &all_levels);
        let levels = keep_levels_near(all_levels, preferred, share);
        if levels.len() > 1 {
            let (mut group_levels, mut others) = (vec![], vec![]);
            let mut def_key = String::new();
            for lvl in &levels {
                let Some(slot) = free.pop_front() else { break };
                let key = format!("{base_key}-{}", lvl.suffix);
                new_models.push((key.clone(), build_catalog_entry(&slot, p, m, cfg, &format!("{display} ({})", lvl.display), lvl.suffix, lvl.num)));
                if lvl.suffix == preferred {
                    def_key = key;
                } else {
                    others.push(key);
                }
                group_levels.push(json!({"thinkingSuffix": lvl.suffix, "thinkingDisplayName": lvl.display}));
            }
            let def_suffix = if def_key.is_empty() { levels[0].suffix } else { preferred };
            // Default level first in agentModelSorts so it is selected.
            if !def_key.is_empty() {
                added.push(def_key);
            }
            added.extend(others);
            new_groups.push((base_key, json!({"displayName": display, "defaultThinkingSuffix": def_suffix, "supportedThinkingLevels": group_levels})));
        } else {
            let Some(slot) = free.pop_front() else { continue };
            new_models.push((base_key.clone(), build_catalog_entry(&slot, p, m, cfg, &display, &default_suffix(m), default_level_num(m))));
            added.push(base_key);
        }
    }
    if added.is_empty() {
        return;
    }
    // Opt-in: expose Antigravity's tier-gated Orchestrator mode selector.
    let mut orch_entry = None;
    if want_orchestrator
        && let Some(orch) = first_orchestrator_model(cfg)
        && let Some(slot) = free.pop_front()
    {
        let mut e = build_catalog_entry(&slot, &ProviderConfig::default(), orch, cfg, "Orchestrator", &default_suffix(orch), default_level_num(orch));
        e.insert("recommended".into(), Value::Bool(false));
        orch_entry = Some((ORCHESTRATOR_KEY.to_string(), e));
        added.push(ORCHESTRATOR_KEY.into());
    }
    let models = doc.get_mut("models").and_then(Value::as_object_mut).unwrap();
    for (k, v) in new_models.into_iter().chain(orch_entry) {
        models.insert(k, Value::Object(v));
    }
    if let Some(g) = doc.get_mut("groupedModels").and_then(Value::as_object_mut) {
        for (k, v) in new_groups {
            g.insert(k, v);
        }
    }
    append_to_agent_model_sorts(doc, &added);
}

fn append_to_agent_model_sorts(doc: &mut Map<String, Value>, keys: &[String]) {
    let key_vals = || Value::Array(keys.iter().cloned().map(Value::String).collect());
    let sorts = match doc.get_mut("agentModelSorts").and_then(Value::as_array_mut) {
        Some(s) if !s.is_empty() => s,
        _ => {
            doc.insert("agentModelSorts".into(), json!([{"displayName": "Recommended", "groups": [{"displayName": "Models", "modelIds": key_vals()}]}]));
            return;
        }
    };
    let idx = sorts.iter().position(|it| it.get("displayName").and_then(Value::as_str).is_some_and(|d| d.eq_ignore_ascii_case("recommended"))).unwrap_or(0);
    let Some(sort) = sorts[idx].as_object_mut() else { return };
    let groups = match sort.get_mut("groups").and_then(Value::as_array_mut) {
        Some(g) if !g.is_empty() => g,
        _ => {
            sort.insert("groups".into(), json!([{"displayName": "Models", "modelIds": key_vals()}]));
            return;
        }
    };
    let Some(g0) = groups[0].as_object_mut() else { return };
    let mut existing = g0.get("modelIds").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut seen: HashSet<String> = existing.iter().filter_map(|v| v.as_str().map(String::from)).collect();
    for k in keys {
        if seen.insert(k.clone()) {
            existing.push(Value::String(k.clone()));
        }
    }
    g0.insert("modelIds".into(), Value::Array(existing));
}

fn enabled_keys_for_role(cfg: &Config, role: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in cfg.providers.iter().filter(|p| p.enabled) {
        for m in p.models.iter().filter(|m| m.enabled && m.allows_role(role)) {
            let k = format!("liftgate/{}", model_alias(m));
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

fn append_unique(mut dst: Vec<String>, add: &[String]) -> Vec<String> {
    for s in add {
        if !dst.contains(s) {
            dst.push(s.clone());
        }
    }
    dst
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct RolesPayload {
    orchestrators: Vec<String>,
    executors: Vec<String>,
}

fn inject_roles_flag_list(mut flags: Vec<Value>, cfg: &Config) -> Vec<Value> {
    let orch = enabled_keys_for_role(cfg, "orchestrator");
    let exec = enabled_keys_for_role(cfg, "executor");
    if orch.is_empty() && exec.is_empty() {
        return flags;
    }
    let idx = flags.iter().position(|f| f.get("name").and_then(Value::as_str) == Some("orchestrator-model-roles"));
    let mut roles = RolesPayload {
        orchestrators: ["gemini-4-neon", "gemini-4-carbon", "gemini-4-argon", "claude-opus-5-5"].map(String::from).to_vec(),
        executors: ["gemini-4-hydrogen", "claude-sonnet-5-5"].map(String::from).to_vec(),
    };
    if let Some(raw) = idx.and_then(|i| flags[i].get("stringValue")).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
        && let Ok(parsed) = crate::jsonutil::from_slice_lenient::<RolesPayload>(raw.as_bytes())
    {
        roles = parsed;
    }
    if cfg.antigravity.unlock_orchestrator {
        // Liftgate keys first: the UI defaults to the first enabled model per role.
        roles.orchestrators = append_unique(orch, &roles.orchestrators);
        roles.executors = append_unique(exec, &roles.executors);
    } else {
        roles.orchestrators = append_unique(roles.orchestrators, &orch);
        roles.executors = append_unique(roles.executors, &exec);
    }
    let encoded = serde_json::to_string(&roles).unwrap_or_default();
    match idx.and_then(|i| flags[i].as_object_mut()) {
        Some(f) => {
            f.insert("stringValue".into(), Value::String(encoded));
        }
        None => flags.push(json!({"name": "orchestrator-model-roles", "stringValue": encoded})),
    }
    flags
}

fn has_role_keys(cfg: &Config) -> bool {
    !enabled_keys_for_role(cfg, "orchestrator").is_empty() || !enabled_keys_for_role(cfg, "executor").is_empty()
}

pub(crate) fn inject_roles_into_experiments(doc: &mut Map<String, Value>, cfg: &Config) {
    if !has_role_keys(cfg) {
        return;
    }
    let flags = doc.get("flags").and_then(Value::as_array).cloned().unwrap_or_default();
    doc.insert("flags".into(), Value::Array(inject_roles_flag_list(flags, cfg)));
}

pub(crate) fn inject_roles_into_ai_code_config(doc: &mut Map<String, Value>, cfg: &Config) {
    if !has_role_keys(cfg) {
        return;
    }
    if !doc.get("experimentConfig").is_some_and(Value::is_object) {
        doc.insert("experimentConfig".into(), Value::Object(Map::new()));
    }
    let exp = doc.get_mut("experimentConfig").and_then(Value::as_object_mut).unwrap();
    let flags = exp.get("experimentFlags").and_then(Value::as_array).cloned().unwrap_or_default();
    exp.insert("experimentFlags".into(), Value::Array(inject_roles_flag_list(flags, cfg)));
}
