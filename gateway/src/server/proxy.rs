//! Gemini wire proxy: routes generateContent / streamGenerateContent to
//! Anthropic Messages, OpenAI Chat Completions or OpenAI Responses (incl. the
//! ChatGPT Codex backend with account-pool failover).

use super::*;
use crate::auth::{self, AUTH_MODE_CODEX, PoolExhaustedError, TokenInfo};
use crate::config::{Config, ProviderConfig, SecretString};
use crate::protocol::{self, GeminiRequest, GeminiResponse, ReplayCache, StreamTranslator, UsageSnapshot};
use crate::router::{self, Permit, ResolvedTarget};
use crate::telemetry::RequestEvent;
use anyhow::anyhow;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const ANTHROPIC_VERSION: &str = "2023-06-01";
pub(crate) const ANTHROPIC_VERSION_HEADER: &str = ANTHROPIC_VERSION;

/// Outcome of one target attempt.
enum Attempt {
    Unary { body: GeminiResponse, usage: UsageSnapshot, ttft_ms: i64, account_id: String },
    Stream { resp: reqwest::Response, translator: Box<dyn StreamTranslator>, req_start: Instant, account_id: String, on_success: Option<Box<dyn FnOnce() + Send>> },
}

/// Failed attempt (nothing written to the client yet).
struct AttemptError {
    status: u16,
    err: anyhow::Error,
    account_id: String,
}

fn fail(status: u16, err: impl Into<anyhow::Error>) -> AttemptError {
    AttemptError { status, err: err.into(), account_id: String::new() }
}

/// Upstream failure on one ChatGPT account (the pool classifies cooldowns).
#[derive(Debug)]
struct AccountFailure {
    status: u16,
    body: Vec<u8>,
    retry_after: String,
    msg: String,
}
impl std::fmt::Display for AccountFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for AccountFailure {}

pub(crate) fn parse_gemini_action_path(path: &str) -> Option<(String, String)> {
    let p = path.trim_start_matches('/');
    let rest = if let Some(i) = p.find("v1beta/models/") {
        &p[i + "v1beta/models/".len()..]
    } else if let Some(i) = p.find("v1/models/") {
        &p[i + "v1/models/".len()..]
    } else if let Some(r) = p.strip_prefix("models/") {
        r
    } else {
        &p[p.find("models/")? + "models/".len()..]
    };
    let colon = rest.rfind(':')?;
    if colon == 0 || colon == rest.len() - 1 {
        return None;
    }
    let (model, action) = (rest[..colon].trim(), rest[colon + 1..].trim());
    matches!(action, "generateContent" | "streamGenerateContent" | "countTokens").then(|| (model.to_string(), action.to_string()))
}

fn has_versioned_or_openai_suffix(base: &str) -> bool {
    let low = base.trim().trim_end_matches('/').to_ascii_lowercase();
    ["/v1", "/v2", "/v3", "/v4", "/v1beta", "/v1beta/openai", "/openai"].iter().any(|s| low.ends_with(s))
}

pub(crate) fn build_anthropic_messages_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/v1/messages") {
        b.into()
    } else if b.ends_with("/v1") {
        format!("{b}/messages")
    } else {
        format!("{b}/v1/messages")
    }
}

pub(crate) fn build_openai_chat_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/chat/completions") {
        b.into()
    } else if has_versioned_or_openai_suffix(b) {
        format!("{b}/chat/completions")
    } else {
        format!("{b}/v1/chat/completions")
    }
}

pub(crate) fn build_openai_responses_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/responses") {
        b.into()
    } else if has_versioned_or_openai_suffix(b) {
        format!("{b}/responses")
    } else {
        format!("{b}/v1/responses")
    }
}

pub(crate) fn build_models_list_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if let Some(x) = b.strip_suffix("/chat/completions") {
        format!("{x}/models")
    } else if let Some(x) = b.strip_suffix("/responses") {
        format!("{x}/models")
    } else if let Some(x) = b.strip_suffix("/messages").filter(|_| b.ends_with("/v1/messages")) {
        format!("{x}/models")
    } else if has_versioned_or_openai_suffix(b) {
        format!("{b}/models")
    } else {
        format!("{b}/v1/models")
    }
}

pub(crate) fn is_official_openai_base(base: &str) -> bool {
    url::Url::parse(base.trim()).is_ok_and(|u| u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("api.openai.com")) && u.port().is_none())
}

pub(crate) fn derive_prompt_cache_key(provider_id: &str, model_id: &str) -> String {
    format!("liftgate-{}", hex::encode(&Sha256::digest(format!("{provider_id}:{model_id}").as_bytes())[..8]))
}

/// Strips echoed upstream bodies so prompt/tool content never reaches metrics.json.
fn sanitize_telemetry_error(status: u16, safe: &str) -> String {
    if safe.is_empty() {
        String::new()
    } else if safe.contains("stream already committed") || safe.contains("stream interrupted") {
        "stream interrupted mid-response".into()
    } else if safe.contains("upstream network error") {
        "upstream network error".into()
    } else if status >= 400 {
        format!("upstream HTTP {status}")
    } else {
        protocol::truncate(safe, 120).into()
    }
}

fn new_request_id() -> String {
    let mut b = [0u8; 6];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
    format!("req_{}", hex::encode(b))
}

/// The reasoning effort actually sent upstream, as the protocol mappers send
/// it (e.g. Codex "ultra" goes out as "max"); empty for non-reasoning models.
fn resolve_logged_effort(req: &GeminiRequest, t: &ResolvedTarget) -> String {
    if !t.model.reasoning || t.model.thinking.mode.eq_ignore_ascii_case("off") {
        return String::new();
    }
    let mut effort = t.effort_override.clone();
    if effort.is_empty() {
        effort = req.generation_config.as_ref().and_then(|g| g.thinking_config.as_ref()).map(|t| t.thinking_level.trim().to_lowercase()).unwrap_or_default();
    }
    if effort.is_empty() {
        effort = t.model.thinking.default_level.clone();
    }
    if effort.is_empty() {
        return "high".into();
    }
    if effort.eq_ignore_ascii_case("off") {
        return String::new();
    }
    match t.provider.api.as_str() {
        "openai-responses" => protocol::responses::map_responses_effort(&effort, &t.model.thinking.efforts),
        "openai-compatible" => protocol::openai::map_openai_effort(&effort).into(),
        _ => effort,
    }
}

fn route_headers(t: &ResolvedTarget, account_id: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    let mut put = |k: &'static str, v: &str| {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(k, v);
        }
    };
    put("x-liftgate-provider", &t.provider.id);
    put("x-liftgate-model", &t.model.id);
    put("x-liftgate-route", &t.reason);
    if !account_id.is_empty() {
        put("x-liftgate-account", account_id);
    }
    h
}

pub(super) async fn handle_gemini_proxy(s: Shared, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_string();
    if parts.method == Method::GET && matches!(path.as_str(), "/v1beta/models" | "/models" | "/v1beta/models/" | "/models/") {
        return list_models(&s);
    }
    if parts.method != Method::POST {
        return gemini_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let Some((mut requested, action)) = parse_gemini_action_path(&path) else {
        return gemini_error(StatusCode::NOT_FOUND, &format!("unsupported Gemini endpoint: {path}"));
    };
    // "<model>@<effort>" carries an explicit effort from the model picker.
    let mut explicit_effort = String::new();
    if let Some(at) = requested.rfind('@').filter(|&i| i > 0 && i < requested.len() - 1) {
        explicit_effort = requested[at + 1..].trim().to_lowercase();
        requested = requested[..at].trim().to_string();
    }
    let raw = match axum::body::to_bytes(body, 32 << 20).await {
        Ok(b) => b,
        Err(_) => return gemini_error(StatusCode::BAD_REQUEST, "failed to read request body"),
    };
    let g_req: GeminiRequest = match crate::jsonutil::from_slice_lenient(&raw) {
        Ok(r) => r,
        Err(e) => return gemini_error(StatusCode::BAD_REQUEST, &format!("invalid Gemini JSON request: {e}")),
    };
    let sig = protocol::extract_request_signals(&g_req);
    if action == "countTokens" {
        return json_resp(StatusCode::OK, json!({"totalTokens": sig.approx_input_tokens}));
    }
    let permit = match s.guard.acquire() {
        Ok(p) => p,
        Err(e) => return gemini_error(StatusCode::TOO_MANY_REQUESTS, &e.to_string()),
    };
    let cfg = s.store.get();
    let mut plan = match router::resolve(&cfg, &requested, &sig, Some(&s.guard)) {
        Ok(p) => p,
        Err(e) => return gemini_error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()),
    };
    if !explicit_effort.is_empty() && plan.primary.effort_override.is_empty() {
        plan.primary.effort_override = explicit_effort;
    }
    let is_stream = action == "streamGenerateContent";
    let query = parts.uri.query().unwrap_or("");
    let mut want_sse = url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "alt" && v.eq_ignore_ascii_case("sse"));
    if is_stream && !want_sse && header_str(&parts.headers, header::ACCEPT).contains("text/event-stream") {
        want_sse = true;
    }

    let req_id = new_request_id();
    let start = Instant::now();
    let mut targets = vec![plan.primary];
    targets.extend(plan.fallbacks);
    let (mut last_err, mut last_status) = (String::new(), 0u16);
    let mut permit = Some(permit);

    for (idx, target) in targets.into_iter().enumerate() {
        let base_event = RequestEvent {
            id: req_id.clone(),
            requested_model: requested.clone(),
            provider_id: target.provider.id.clone(),
            model_id: target.model.id.clone(),
            model_ref: target.reference.clone(),
            route_reason: target.reason.clone(),
            stream: is_stream,
            fallback_used: idx > 0,
            ..Default::default()
        };
        let mut release = ProbeRelease { guard: s.guard.clone(), provider_id: target.provider.id.clone(), armed: true };
        let result = match target.provider.api.as_str() {
            "openai-compatible" => execute_openai(&s, &cfg, &g_req, &target, is_stream).await,
            "openai-responses" => execute_responses(&s, &cfg, &g_req, &target, is_stream).await,
            _ => execute_anthropic(&s, &cfg, &g_req, &target, is_stream).await,
        };
        // From here every branch records an outcome (the stream task does it
        // for committed streams).
        release.armed = false;
        match result {
            Ok(Attempt::Unary { body, usage, ttft_ms, account_id }) => {
                s.guard.record_success(&target.provider.id);
                let ev = RequestEvent {
                    timestamp: Some(chrono::Utc::now()),
                    account_id: account_id.clone(),
                    effort: resolve_logged_effort(&g_req, &target),
                    status_code: 200,
                    latency_ms: start.elapsed().as_millis() as i64,
                    ttft_ms,
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    cache_read_tokens: usage.cache_read_tokens,
                    cache_create_tokens: usage.cache_creation_tokens,
                    context_window: target.model.context_window,
                    ..base_event
                };
                s.telemetry.record(ev);
                let mut resp = json_resp(StatusCode::OK, &body);
                resp.headers_mut().extend(route_headers(&target, &account_id));
                return resp;
            }
            Ok(Attempt::Stream { resp, translator, req_start, account_id, on_success }) => {
                let ev = RequestEvent { account_id: account_id.clone(), effort: resolve_logged_effort(&g_req, &target), context_window: target.model.context_window, ..base_event };
                let headers = route_headers(&target, &account_id);
                let ctx = StreamCtx { state: s.clone(), target, event: ev, start, req_start, want_sse, permit: permit.take(), on_success };
                return stream_response(ctx, resp, translator, headers);
            }
            Err(ae) => {
                let safe = redact_provider_secrets(&format!("{:#}", ae.err), &target.provider);
                if ae.status == 0 || ae.status >= 500 || ae.status == 429 {
                    s.guard.record_failure(&target.provider.id, &sanitize_telemetry_error(ae.status, &safe));
                } else {
                    // Neutral outcome (non-retryable 4xx): release any half-open probe.
                    s.guard.record_neutral(&target.provider.id);
                }
                let recorded = if ae.status == 0 { 502 } else { ae.status };
                s.telemetry.record(RequestEvent {
                    timestamp: Some(chrono::Utc::now()),
                    account_id: ae.account_id.clone(),
                    status_code: recorded as i64,
                    latency_ms: start.elapsed().as_millis() as i64,
                    error: sanitize_telemetry_error(recorded, &safe),
                    ..base_event
                });
                last_err = safe;
                last_status = ae.status;
                // Fall back only on transient/upstream failures.
                if (400..500).contains(&ae.status) && ae.status != 429 && ae.status != 408 {
                    break;
                }
            }
        }
    }
    let status = if last_status < 400 { 502 } else { last_status };
    let msg = if last_err.is_empty() { "all upstream targets failed".to_string() } else { last_err };
    gemini_error(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), &msg)
}

fn header_str(h: &HeaderMap, k: impl header::AsHeaderName) -> &str {
    h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn list_models(s: &Shared) -> Response {
    let cfg = s.store.get();
    let mut models = vec![];
    for p in cfg.providers.iter().filter(|p| p.enabled) {
        for m in p.models.iter().filter(|m| m.enabled) {
            let alias = if m.alias.is_empty() { m.id.to_lowercase() } else { m.alias.clone() };
            models.push(protocol::GeminiModelInfo {
                name: format!("models/{alias}"),
                display_name: format!("{} [{}]", m.name, p.name),
                description: format!("Liftgate via {} ({}) — inputs: {}", p.id, p.api, m.inputs.join(",")),
                input_token_limit: m.context_window,
                output_token_limit: m.max_tokens,
                supported_generation_methods: vec!["generateContent".into(), "streamGenerateContent".into(), "countTokens".into()],
            });
        }
    }
    json_resp(StatusCode::OK, protocol::GeminiModelList { models })
}

/// Sends a POST with retries on network errors / 5xx / 429.
async fn send_with_retries(s: &AppState, retries: i64, build: impl Fn() -> reqwest::RequestBuilder) -> anyhow::Result<reqwest::Response> {
    let retries = retries.max(0);
    let mut try_ = 0;
    loop {
        let res = s.send(build()).await;
        let retryable = match &res {
            Ok(r) => r.status().as_u16() >= 500 || r.status().as_u16() == 429,
            Err(_) => true,
        };
        if !retryable || try_ >= retries {
            return res;
        }
        try_ += 1;
        tokio::time::sleep(Duration::from_millis(250 * try_ as u64)).await;
    }
}

async fn upstream_error(provider_id: &str, resp: reqwest::Response) -> AttemptError {
    let status = resp.status().as_u16();
    let body = resp.bytes().await.unwrap_or_default();
    let msg = String::from_utf8_lossy(&body[..body.len().min(8192)]).trim().to_string();
    fail(status, anyhow!("upstream {provider_id} HTTP {status}: {}", protocol::truncate(&msg, 400)))
}

fn net_error(provider_id: &str, e: anyhow::Error) -> AttemptError {
    fail(502, anyhow!("upstream network error ({provider_id}): {e:#}"))
}

async fn read_json_limited<T: serde::de::DeserializeOwned>(resp: reqwest::Response, what: &str) -> Result<T, anyhow::Error> {
    let b = resp.bytes().await.map_err(|e| anyhow!("{what}: {e}"))?;
    if b.len() > 32 << 20 {
        return Err(anyhow!("{what}: response too large"));
    }
    crate::jsonutil::from_slice_lenient(&b).map_err(|e| anyhow!("{what}: {e}"))
}

async fn execute_anthropic(s: &Shared, cfg: &Config, req: &GeminiRequest, t: &ResolvedTarget, is_stream: bool) -> Result<Attempt, AttemptError> {
    let opts = protocol::TranslateOptions {
        model: t.model.clone(),
        stream: is_stream,
        effort_override: t.effort_override.clone(),
        prompt_cache: cfg.routing.prompt_cache_control,
        skip_cache: t.reason == "background-guard",
        ..Default::default()
    };
    let a_req = protocol::gemini_to_anthropic(req, &opts).map_err(|e| fail(400, e))?;
    let payload = serde_json::to_vec(&a_req).map_err(|e| fail(500, e))?;
    let endpoint = build_anthropic_messages_url(&t.provider.base_url);
    let req_start = Instant::now();
    let headers = provider_headers(&t.provider);
    let resp = send_with_retries(s, cfg.guardrails.max_retries, || {
        let mut rb = s.http.post(&endpoint).headers(headers.clone()).header(header::CONTENT_TYPE, "application/json").header("anthropic-version", ANTHROPIC_VERSION).body(payload.clone());
        if is_stream {
            rb = rb.header(header::ACCEPT, "text/event-stream");
        }
        rb
    })
    .await
    .map_err(|e| net_error(&t.provider.id, e))?;
    if resp.status().as_u16() >= 400 {
        return Err(upstream_error(&t.provider.id, resp).await);
    }
    if !is_stream {
        let ttft = req_start.elapsed().as_millis() as i64;
        let a_resp: protocol::AnthropicResponse = read_json_limited(resp, "decode upstream unary response").await.map_err(|e| fail(502, e))?;
        let (body, usage) = protocol::anthropic_unary_to_gemini(&a_resp, &t.reference, None);
        return Ok(Attempt::Unary { body, usage, ttft_ms: ttft, account_id: String::new() });
    }
    Ok(Attempt::Stream { resp, translator: Box::new(protocol::AnthropicStreamTranslator::new(&t.reference, None)), req_start, account_id: String::new(), on_success: None })
}

async fn execute_openai(s: &Shared, cfg: &Config, req: &GeminiRequest, t: &ResolvedTarget, is_stream: bool) -> Result<Attempt, AttemptError> {
    let opts = protocol::TranslateOptions { model: t.model.clone(), stream: is_stream, effort_override: t.effort_override.clone(), ..Default::default() };
    let o_req = protocol::gemini_to_openai(req, &opts).map_err(|e| fail(400, e))?;
    let payload = serde_json::to_vec(&o_req).map_err(|e| fail(500, e))?;
    let endpoint = build_openai_chat_url(&t.provider.base_url);
    let mut prov = t.provider.clone();
    if prov.auth_type.is_empty() {
        prov.auth_type = "bearer".into();
    }
    let headers = provider_headers(&prov);
    let req_start = Instant::now();
    let resp = send_with_retries(s, cfg.guardrails.max_retries, || {
        let mut rb = s.http.post(&endpoint).headers(headers.clone()).header(header::CONTENT_TYPE, "application/json").body(payload.clone());
        if is_stream {
            rb = rb.header(header::ACCEPT, "text/event-stream");
        }
        rb
    })
    .await
    .map_err(|e| net_error(&t.provider.id, e))?;
    if resp.status().as_u16() >= 400 {
        return Err(upstream_error(&t.provider.id, resp).await);
    }
    if !is_stream {
        let ttft = req_start.elapsed().as_millis() as i64;
        let o_resp: protocol::OpenAIResponse = read_json_limited(resp, "decode openai unary response").await.map_err(|e| fail(502, e))?;
        protocol::validate_openai_unary(&o_resp).map_err(|e| fail(502, e))?;
        let (body, usage) = protocol::openai_unary_to_gemini(&o_resp, &t.reference);
        return Ok(Attempt::Unary { body, usage, ttft_ms: ttft, account_id: String::new() });
    }
    Ok(Attempt::Stream { resp, translator: Box::new(protocol::OpenAIStreamTranslator::new(&t.reference)), req_start, account_id: String::new(), on_success: None })
}

async fn execute_responses(s: &Shared, cfg: &Config, req: &GeminiRequest, t: &ResolvedTarget, is_stream: bool) -> Result<Attempt, AttemptError> {
    if t.provider.auth_type != "chatgpt-oauth" {
        return responses_once(s, cfg, req, t, is_stream, None).await;
    }
    // ChatGPT subscription: rotate across the account pool. Per-account
    // cooldowns absorb 429/auth failures without tripping the provider
    // breaker while another account can still serve the request.
    let mut exclude = HashSet::new();
    let mut last: Option<AttemptError> = None;
    for _ in 0..32 {
        let ti = match s.siwc.select_pool_candidate(&t.provider.account_id, &t.model.id, &exclude).await {
            Ok(ti) => ti,
            Err(e) => {
                let exhausted = e.downcast_ref::<PoolExhaustedError>().is_some();
                if exhausted && (last.as_ref().is_some_and(|l| l.status == 429) || exclude.is_empty()) {
                    return Err(fail(429, e));
                }
                if let Some(l) = last.filter(|_| !exclude.is_empty()) {
                    return Err(l);
                }
                return Err(fail(if exhausted { 429 } else { 401 }, e));
            }
        };
        let account = ti.account.id.clone();
        match responses_once(s, cfg, req, t, is_stream, Some(ti)).await {
            Ok(Attempt::Unary { body, usage, ttft_ms, account_id }) => {
                s.siwc.mark_account_success(&account, &t.model.id);
                return Ok(Attempt::Unary { body, usage, ttft_ms, account_id });
            }
            Ok(Attempt::Stream { resp, translator, req_start, account_id, .. }) => {
                let siwc = s.siwc.clone();
                let model = t.model.id.clone();
                let acc = account.clone();
                let on_success: Box<dyn FnOnce() + Send> = Box::new(move || siwc.mark_account_success(&acc, &model));
                return Ok(Attempt::Stream { resp, translator, req_start, account_id, on_success: Some(on_success) });
            }
            Err(mut ae) => {
                ae.account_id = account.clone();
                let Some(af) = ae.err.downcast_ref::<AccountFailure>() else {
                    // Local failure (translation, decode): not the account's fault.
                    return Err(ae);
                };
                let (failover, _) = s.siwc.mark_account_failed(&account, &t.model.id, af.status, &af.body, &af.retry_after);
                if !failover {
                    // Request-scoped error: identical on every account.
                    return Err(ae);
                }
                exclude.insert(account);
                last = Some(ae);
            }
        }
    }
    Err(last.unwrap_or_else(|| fail(429, anyhow!("ChatGPT account pool exhausted"))))
}

/// One upstream attempt. `ti` is the pool account for ChatGPT providers.
async fn responses_once(s: &Shared, cfg: &Config, req: &GeminiRequest, t: &ResolvedTarget, is_stream: bool, ti: Option<TokenInfo>) -> Result<Attempt, AttemptError> {
    let is_siwc = ti.is_some();
    let official = is_siwc || is_official_openai_base(&t.provider.base_url);
    let is_codex = ti.as_ref().is_some_and(|ti| ti.auth_mode == AUTH_MODE_CODEX);
    let cache_key = derive_prompt_cache_key(&t.provider.id, &t.model.id);
    let opts = protocol::ResponsesOptions {
        base: protocol::TranslateOptions {
            model: t.model.clone(),
            stream: is_stream,
            effort_override: t.effort_override.clone(),
            prompt_cache: cfg.routing.prompt_cache_control,
            skip_cache: t.reason == "background-guard",
            prompt_cache_key: cache_key.clone(),
            ..Default::default()
        },
        official_openai: official,
        subscription: is_siwc && !is_codex,
        codex_backend: is_codex,
    };
    let r_req = protocol::gemini_to_responses(req, &opts).map_err(|e| fail(400, e))?;
    let payload = serde_json::to_vec(&r_req).map_err(|e| fail(500, e))?;

    let mut prov: ProviderConfig = t.provider.clone();
    let mut endpoint = build_openai_responses_url(&prov.base_url);
    let (mut token, mut codex_account) = (String::new(), String::new());
    if let Some(ti) = &ti {
        token = ti.access_token.clone();
        codex_account = ti.chatgpt_account_id.clone();
        prov.auth_type = "bearer".into();
        prov.api_key = SecretString::new(&token);
        endpoint = if is_codex { s.siwc.codex_responses_url() } else { format!("{}/responses", s.siwc.resource_url().trim_end_matches('/')) };
    } else if prov.auth_type.is_empty() {
        prov.auth_type = "bearer".into();
    }
    // Account rotation handles transient failures for subscriptions.
    let retries = if is_siwc { 0 } else { cfg.guardrails.max_retries };
    let req_start = Instant::now();
    let account_fail = |status: u16, body: Vec<u8>, retry_after: String, msg: String| AttemptError { status, err: AccountFailure { status, body, retry_after, msg }.into(), account_id: String::new() };

    let mut refreshed = false;
    let resp = loop {
        let headers = provider_headers(&prov);
        let build = || {
            let mut rb = s.http.post(&endpoint).headers(headers.clone()).header(header::CONTENT_TYPE, "application/json").body(payload.clone());
            if is_stream || is_codex {
                rb = rb.header(header::ACCEPT, "text/event-stream");
            }
            if is_codex {
                rb = auth::apply_codex_headers(rb, &codex_account, &cache_key);
            }
            rb
        };
        let res = send_with_retries(s, retries, build).await;
        // A subscription token can be revoked before its stated expiry:
        // force one refresh and retry once.
        if let (Ok(r), Some(ti)) = (&res, &ti)
            && r.status().as_u16() == 401
            && !refreshed
        {
            refreshed = true;
            match s.siwc.refresh_token_for_account(&ti.account.id, &token).await {
                Ok(rti) => {
                    token = rti.access_token;
                    codex_account = rti.chatgpt_account_id;
                    prov.api_key = SecretString::new(&token);
                    continue;
                }
                Err(e) => return Err(account_fail(401, vec![], String::new(), e.to_string())),
            }
        }
        match res {
            Ok(r) => break r,
            Err(e) if is_siwc => return Err(account_fail(0, vec![], String::new(), format!("upstream network error ({}): {e:#}", t.provider.id))),
            Err(e) => return Err(net_error(&t.provider.id, e)),
        }
    };
    let status = resp.status().as_u16();
    if status >= 400 {
        if is_siwc {
            let retry_after = resp.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let body = resp.bytes().await.unwrap_or_default();
            let body = body[..body.len().min(8192)].to_vec();
            let msg = auth::format_siwc_error(status, &body).to_string();
            return Err(account_fail(status, body, retry_after, msg));
        }
        return Err(upstream_error(&t.provider.id, resp).await);
    }
    let account_id = ti.as_ref().map(|t| t.account.id.clone()).unwrap_or_default();
    if !is_stream {
        let ttft = req_start.elapsed().as_millis() as i64;
        let obj: protocol::ResponsesObject = if is_codex {
            // The Codex backend always streams, even for unary callers.
            let b = resp.bytes().await.map_err(|e| fail(502, anyhow!("collect codex responses stream: {e}")))?;
            protocol::collect_responses_sse(&b).map_err(|e| fail(502, anyhow!("collect codex responses stream: {e}")))?
        } else {
            read_json_limited(resp, "decode responses unary payload").await.map_err(|e| fail(502, e))?
        };
        let cache: &ReplayCache = &protocol::DEFAULT_REPLAY_CACHE;
        let (body, usage) = protocol::responses_unary_to_gemini(&obj, &t.reference, official, cache).map_err(|e| fail(502, e))?;
        return Ok(Attempt::Unary { body, usage, ttft_ms: ttft, account_id });
    }
    Ok(Attempt::Stream { resp, translator: Box::new(protocol::ResponsesStreamTranslator::new(&t.reference, official, None)), req_start, account_id, on_success: None })
}

/// Records a neutral outcome — releasing a half-open probe — when the
/// request future is dropped (client disconnected) before an outcome was
/// recorded; otherwise the provider would stay excluded until the probe
/// timeout.
struct ProbeRelease {
    guard: router::Guard,
    provider_id: String,
    armed: bool,
}

impl Drop for ProbeRelease {
    fn drop(&mut self) {
        if self.armed {
            self.guard.record_neutral(&self.provider_id);
        }
    }
}

struct StreamCtx {
    state: Shared,
    target: ResolvedTarget,
    event: RequestEvent,
    start: Instant,
    req_start: Instant,
    want_sse: bool,
    permit: Option<Permit>,
    on_success: Option<Box<dyn FnOnce() + Send>>,
}

enum StreamEnd {
    Done,
    ClientGone,
    Failed(String),
}

/// Commits a 200 streaming response and pumps upstream SSE → Gemini chunks
/// (SSE or a JSON array) on a task, recording the outcome when it ends.
fn stream_response(ctx: StreamCtx, resp: reqwest::Response, mut translator: Box<dyn StreamTranslator>, mut headers: HeaderMap) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<bytes::Bytes, std::io::Error>>(32);
    let want_sse = ctx.want_sse;
    tokio::spawn(async move {
        let StreamCtx { state, target, mut event, start, req_start, permit, on_success, .. } = ctx;
        let _permit = permit;
        let mut ttft_ms = 0i64;
        let mut array_started = false;
        let mut send = async |chunks: Vec<GeminiResponse>, ttft: &mut i64| -> bool {
            for c in chunks {
                if *ttft == 0 {
                    *ttft = req_start.elapsed().as_millis().max(1) as i64;
                }
                let json = serde_json::to_string(&c).unwrap_or_default();
                let out = if want_sse {
                    format!("data: {json}\n\n")
                } else if array_started {
                    format!(",\n{json}")
                } else {
                    array_started = true;
                    json
                };
                if tx.send(Ok(out.into())).await.is_err() {
                    return false;
                }
            }
            true
        };
        let mut end = StreamEnd::Done;
        if !want_sse && tx.send(Ok(bytes::Bytes::from_static(b"["))).await.is_err() {
            end = StreamEnd::ClientGone;
        }
        let mut parser = protocol::SseParser::new();
        let mut body = resp.bytes_stream();
        while matches!(end, StreamEnd::Done) {
            // Watch the client too: an upstream that stalls must not keep the
            // task (and a half-open probe) alive after the client left.
            let next = tokio::select! {
                n = body.next() => n,
                _ = tx.closed() => {
                    end = StreamEnd::ClientGone;
                    break;
                }
            };
            match next {
                Some(Ok(chunk)) => {
                    let events = match parser.feed(&chunk) {
                        Ok(e) => e,
                        Err(e) => {
                            end = StreamEnd::Failed(e.to_string());
                            break;
                        }
                    };
                    for ev in events {
                        match translator.on_event(&ev) {
                            Ok(chunks) => {
                                if !send(chunks, &mut ttft_ms).await {
                                    end = StreamEnd::ClientGone;
                                    break;
                                }
                            }
                            Err(e) => {
                                end = StreamEnd::Failed(e.to_string());
                                break;
                            }
                        }
                    }
                }
                Some(Err(e)) => end = StreamEnd::Failed(format!("upstream read error: {e}")),
                None => {
                    let mut tail = vec![];
                    let mut err = None;
                    for ev in parser.finish() {
                        match translator.on_event(&ev) {
                            Ok(c) => tail.extend(c),
                            Err(e) => err = Some(e.to_string()),
                        }
                    }
                    if err.is_none() {
                        match translator.finish() {
                            Ok(c) => tail.extend(c),
                            Err(e) => err = Some(e.to_string()),
                        }
                    }
                    if !send(tail, &mut ttft_ms).await {
                        end = StreamEnd::ClientGone;
                    } else if let Some(e) = err {
                        end = StreamEnd::Failed(e);
                    }
                    break;
                }
            }
        }
        if matches!(end, StreamEnd::Done) && !want_sse && tx.send(Ok(bytes::Bytes::from_static(b"]"))).await.is_err() {
            end = StreamEnd::ClientGone;
        }
        drop(send);
        drop(tx);
        let usage = translator.usage();
        event.timestamp = Some(chrono::Utc::now());
        event.status_code = 200;
        event.latency_ms = start.elapsed().as_millis() as i64;
        event.ttft_ms = ttft_ms;
        event.input_tokens = usage.input_tokens;
        event.output_tokens = usage.output_tokens;
        event.cache_read_tokens = usage.cache_read_tokens;
        event.cache_create_tokens = usage.cache_creation_tokens;
        match end {
            StreamEnd::Done => {
                state.guard.record_success(&target.provider.id);
                if let Some(f) = on_success {
                    f();
                }
            }
            StreamEnd::ClientGone => {
                state.guard.record_neutral(&target.provider.id);
                event.error = "stream interrupted mid-response".into();
            }
            StreamEnd::Failed(e) => {
                let safe = redact_provider_secrets(&e, &target.provider);
                tracing_log(&format!("stream from {} failed: {safe}", target.reference));
                state.guard.record_failure(&target.provider.id, "stream interrupted mid-response");
                event.error = "stream interrupted mid-response".into();
            }
        }
        state.telemetry.record(event);
    });
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(if want_sse { "text/event-stream" } else { "application/json" }));
    let body = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
    let mut resp = Response::new(body);
    *resp.headers_mut() = headers;
    resp
}

pub(crate) fn tracing_log(msg: &str) {
    eprintln!("[liftgate] {msg}");
}
