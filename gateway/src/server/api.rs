//! Admin REST API used by Liftgate Studio, the CLI and the MCP server.
//! JSON shapes match the original Go gateway so existing clients keep working.

use super::proxy::{
    ANTHROPIC_VERSION_HEADER, build_anthropic_messages_url, build_models_list_url, build_openai_chat_url, build_openai_responses_url, derive_prompt_cache_key, is_official_openai_base,
};
use super::*;
use crate::antigravity;
use crate::auth::{self, AUTH_MODE_CODEX, TokenInfo};
use crate::config::{Config, ModelConfig, ProviderConfig, SecretString};
use crate::protocol::{self, GeminiRequest, GeminiResponse};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

type ApiResult = Result<Response, Response>;

pub(super) async fn handle(s: Shared, route: String, req: Request) -> Response {
    let method = req.method().clone();
    let cors = match protect_admin(&method, req.headers()) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut resp = if method == Method::OPTIONS {
        let mut r = StatusCode::NO_CONTENT.into_response();
        r.headers_mut().insert("access-control-allow-methods", HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"));
        r.headers_mut().insert("access-control-allow-headers", HeaderValue::from_static("Content-Type"));
        r
    } else {
        route_request(s, &route, method, req).await.unwrap_or_else(|e| e)
    };
    if let Some(origin) = cors.and_then(|o| HeaderValue::from_str(&o).ok()) {
        resp.headers_mut().insert("access-control-allow-origin", origin);
        resp.headers_mut().insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    resp
}

fn method_not_allowed() -> Response {
    err_json(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

fn require(m: &Method, want: Method) -> Result<(), Response> {
    if *m == want { Ok(()) } else { Err(method_not_allowed()) }
}

async fn route_request(s: Shared, route: &str, m: Method, req: Request) -> ApiResult {
    let get = Method::GET;
    let post = Method::POST;
    match route {
        "overview" => {
            require(&m, get)?;
            Ok(overview(&s))
        }
        "config" => match m {
            Method::GET => Ok(get_config(&s)),
            Method::PUT | Method::POST => update_config(&s, req).await,
            _ => Err(method_not_allowed()),
        },
        "providers/test" => {
            require(&m, post)?;
            test_provider(&s, req).await
        }
        "providers/test-tools" => {
            require(&m, post)?;
            test_tools(&s, req).await
        }
        "providers/models" => {
            require(&m, post)?;
            discover_models(&s, req).await
        }
        "providers/detect-local" => {
            require(&m, get)?;
            Ok(detect_local().await)
        }
        "chatgpt/accounts" => {
            require(&m, get)?;
            chatgpt_accounts(&s)
        }
        "chatgpt/signin" => {
            require(&m, post)?;
            chatgpt_sign_in(&s, req).await
        }
        "chatgpt/import-codex" => {
            require(&m, post)?;
            // The path is fixed (~/.codex/auth.json), never taken from the request.
            let path = s.env.home.join(".codex").join("auth.json");
            match s.siwc.import_codex_auth_file(Some(&path)) {
                Ok(acc) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "account": acc, "accounts": s.siwc.list().unwrap_or_default()}))),
                Err(e) => Ok(json_resp(StatusCode::BAD_REQUEST, json!({"ok": false, "error": e.to_string()}))),
            }
        }
        "chatgpt/signin/status" => {
            require(&m, get)?;
            let st = s.siwc.sign_in_status();
            let mut out = json!({"ok": true, "status": st});
            if st.status == "success" {
                out["account"] = json!(st.account);
                out["accounts"] = json!(s.siwc.list().unwrap_or_default());
            }
            Ok(json_resp(StatusCode::OK, out))
        }
        "chatgpt/cancel" => {
            require(&m, post)?;
            Ok(json_resp(StatusCode::OK, json!({"ok": true, "cancelled": s.siwc.cancel_sign_in()})))
        }
        "chatgpt/activate" => {
            require(&m, post)?;
            let id = required_account_id(req).await?;
            accounts_result(s.siwc.activate(&id))
        }
        "chatgpt/remove" => {
            require(&m, post)?;
            let id = required_account_id(req).await?;
            let r = tokio::time::timeout(Duration::from_secs(10), s.siwc.remove(&id)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out removing account")));
            accounts_result(r)
        }
        "chatgpt/models" => {
            require(&m, post)?;
            chatgpt_models(&s, req).await
        }
        "chatgpt/pool" => {
            require(&m, post)?;
            let body: auth::PoolConfigPatch = decode(req, 16 * 1024, "invalid JSON body").await?;
            match s.siwc.patch_pool_config(body) {
                Ok(pool) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "pool": pool}))),
                Err(e) => Err(err_json(StatusCode::BAD_REQUEST, e.to_string())),
            }
        }
        "plugin/uninstall" => {
            require(&m, post)?;
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct Body {
                cancel: bool,
            }
            // An empty body means "remove"; anything else must parse, so a
            // malformed cancel request is never taken as a removal.
            let raw = read_body(req.into_body(), 1024).await?;
            let body: Body =
                if raw.iter().all(u8::is_ascii_whitespace) { Body::default() } else { serde_json::from_slice(&raw).map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid JSON body"))? };
            let home = &s.env.home;
            if body.cancel {
                let cancelled = antigravity::plugin::cancel_removal(home);
                return Ok(json_resp(StatusCode::OK, json!({"ok": true, "cancelled": cancelled})));
            }
            match antigravity::plugin::request_removal(home) {
                Ok(r) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "removal": r}))),
                Err(e) => Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))),
            }
        }
        "chatgpt/wake" => {
            require(&m, post)?;
            match super::wake::wake_now(&s).await {
                Ok(results) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "results": results, "accounts": s.siwc.list().unwrap_or_default()}))),
                Err(e) => Err(err_json(StatusCode::BAD_REQUEST, e.to_string())),
            }
        }
        "chatgpt/toggle" => {
            require(&m, post)?;
            #[derive(Deserialize, Default)]
            #[serde(default, rename_all = "camelCase")]
            struct B {
                account_id: String,
                enabled: bool,
            }
            let b: B = decode(req, 16 * 1024, "accountId is required").await?;
            if b.account_id.trim().is_empty() {
                return Err(err_json(StatusCode::BAD_REQUEST, "accountId is required"));
            }
            accounts_result(s.siwc.set_account_enabled(b.account_id.trim(), b.enabled))
        }
        "chatgpt/reorder" => {
            require(&m, post)?;
            #[derive(Deserialize, Default)]
            #[serde(default, rename_all = "camelCase")]
            struct B {
                order: Vec<String>,
                account_ids: Vec<String>,
            }
            let b: B = decode(req, 16 * 1024, "invalid JSON body").await?;
            let order = if b.order.is_empty() { b.account_ids } else { b.order };
            if order.is_empty() {
                return Err(err_json(StatusCode::BAD_REQUEST, "order (array of account IDs) is required"));
            }
            accounts_result(s.siwc.reorder_accounts(&order))
        }
        "chatgpt/reset-cooldown" => {
            require(&m, post)?;
            let b: AccountBody = decode_optional(req).await;
            accounts_result(s.siwc.reset_cooldown(b.account_id.trim()))
        }
        "chatgpt/usage" => match m {
            Method::GET | Method::POST => chatgpt_usage(&s, req).await,
            _ => Err(method_not_allowed()),
        },
        "antigravity/sync" => {
            require(&m, post)?;
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct B {
                action: String,
            }
            let b: B = decode_optional(req).await;
            let cfg = s.store.get();
            let r = if b.action == "remove" { antigravity::remove_sync_with(&cfg, &s.env) } else { antigravity::apply_sync_with(&cfg, &s.env) };
            match r {
                Ok(st) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "settingsChanged": st.settings_changed, "antigravity": st}))),
                Err(e) => Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))),
            }
        }
        "events" => {
            require(&m, get)?;
            Ok(live_events(&s))
        }
        "shutdown" => {
            require(&m, post)?;
            // notify_one keeps the permit if the server is not waiting yet.
            s.shutdown.notify_one();
            Ok(json_resp(StatusCode::OK, json!({"ok": true})))
        }
        "metrics/reset" => {
            require(&m, post)?;
            s.telemetry.reset();
            Ok(json_resp(StatusCode::OK, json!({"ok": true})))
        }
        "breaker/reset" => {
            require(&m, post)?;
            s.guard.reset_all();
            Ok(json_resp(StatusCode::OK, json!({"ok": true})))
        }
        _ => Ok((StatusCode::NOT_FOUND, "404 page not found\n").into_response()),
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AccountBody {
    account_id: String,
}

async fn decode<T: serde::de::DeserializeOwned>(req: Request, limit: usize, msg: &str) -> Result<T, Response> {
    let b = read_body(req.into_body(), limit).await?;
    crate::jsonutil::from_slice_lenient(&b).map_err(|_| err_json(StatusCode::BAD_REQUEST, msg))
}

/// Best-effort decode: an empty or invalid body yields the default.
async fn decode_optional<T: serde::de::DeserializeOwned + Default>(req: Request) -> T {
    match axum::body::to_bytes(req.into_body(), 16 * 1024).await {
        Ok(b) => crate::jsonutil::from_slice_lenient(&b).unwrap_or_default(),
        Err(_) => T::default(),
    }
}

async fn required_account_id(req: Request) -> Result<String, Response> {
    let b: AccountBody = decode(req, 16 * 1024, "accountId is required").await?;
    let id = b.account_id.trim().to_string();
    if id.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "accountId is required"));
    }
    Ok(id)
}

fn accounts_result(r: anyhow::Result<Vec<auth::AccountSummary>>) -> ApiResult {
    match r {
        Ok(accounts) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "accounts": accounts}))),
        Err(e) => Err(err_json(StatusCode::BAD_REQUEST, e.to_string())),
    }
}

fn overview(s: &Shared) -> Response {
    let cfg = s.store.get();
    let provider_ids: Vec<String> = cfg.providers.iter().map(|p| p.id.clone()).collect();
    let models: Vec<Value> = cfg
        .providers
        .iter()
        .flat_map(|p| {
            p.models.iter().map(move |m| {
                json!({
                    "ref": format!("{}/{}", p.id, m.id),
                    "alias": m.alias,
                    "name": m.name,
                    "providerId": p.id,
                    "providerName": p.name,
                    "enabled": p.enabled && m.enabled,
                    "inputs": m.inputs,
                    "contextWindow": m.context_window,
                    "maxTokens": m.max_tokens,
                    "tags": m.tags,
                })
            })
        })
        .collect();
    json_resp(
        StatusCode::OK,
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "uptimeSec": s.uptime_sec(),
            "endpoint": antigravity::endpoint_base(&cfg),
            "configPath": s.store.path(),
            "inFlight": s.guard.in_flight(),
            "health": s.guard.snapshot(&provider_ids),
            "models": models,
            "routing": cfg.routing,
            "guardrails": cfg.guardrails,
            "antigravity": antigravity::get_sync_status(&cfg, &s.env),
            "pickerHiddenLevels": super::cloudcode::picker_hidden_levels(&cfg),
            "chatgptAccounts": s.siwc.list().unwrap_or_default(),
            "chatgptPool": s.siwc.pool_config().unwrap_or_default(),
            "pluginRemovalPending": antigravity::plugin::removal_pending(&s.env.home),
            "chatgptWakeModel": super::wake::wake_model(&cfg, &s.siwc.pool_config().map(|c| c.wake_model).unwrap_or_default()).id,
            "summary": s.telemetry.summary(60),
        }),
    )
}

fn get_config(s: &Shared) -> Response {
    // SecretString serializes masked.
    let cfg = s.store.get();
    json_resp(StatusCode::OK, json!({"config": cfg, "configPath": s.store.path(), "endpoint": antigravity::endpoint_base(&cfg)}))
}

async fn update_config(s: &Shared, req: Request) -> ApiResult {
    let sync = req.uri().query().map(|q| url::form_urlencoded::parse(q.as_bytes()).any(|(k, v)| k == "sync" && (v.trim() == "1" || v.trim().eq_ignore_ascii_case("true")))).unwrap_or(false);
    let b = read_body(req.into_body(), 2 << 20).await?;
    let incoming: Config = crate::jsonutil::from_slice_lenient(&b).map_err(|e| err_json(StatusCode::BAD_REQUEST, format!("invalid JSON: {e}")))?;
    let updated = s.store.update_from_api(incoming).map_err(|e| err_json(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    s.guard.update_config(updated.guardrails.clone());
    if sync {
        return Ok(match antigravity::apply_sync_with(&updated, &s.env) {
            Err(e) => json_resp(
                StatusCode::OK,
                json!({"ok": true, "config": updated, "synced": false, "settingsChanged": false, "syncError": format!("{e:#}"), "antigravity": antigravity::get_sync_status(&updated, &s.env)}),
            ),
            Ok(st) => json_resp(StatusCode::OK, json!({"ok": true, "config": updated, "synced": true, "settingsChanged": st.settings_changed, "antigravity": st})),
        });
    }
    Ok(json_resp(StatusCode::OK, json!({"ok": true, "config": updated, "antigravity": antigravity::get_sync_status(&updated, &s.env)})))
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProviderActionReq {
    provider_id: String,
    model_id: String,
    base_url: String,
    api: String,
    #[serde(rename = "auth")]
    auth_type: String,
    api_key: String,
    account_id: String,
    custom_headers: BTreeMap<String, String>,
}

fn is_masked_input(v: &str) -> bool {
    v.is_empty() || v.contains("••••") || v == "[REDACTED]"
}

pub(crate) fn resolve_action_provider(cfg: &Config, req: &ProviderActionReq) -> anyhow::Result<(ProviderConfig, String)> {
    let saved = cfg.providers.iter().find(|p| p.id == req.provider_id);
    // Saved-only lookup (CLI `doctor`, Overview probe button).
    if req.base_url.trim().is_empty() && req.auth_type.trim() != "chatgpt-oauth" {
        let saved = saved.ok_or_else(|| anyhow::anyhow!("provider not found"))?;
        let mut model = req.model_id.trim().to_string();
        if model.is_empty() {
            model = saved.models.first().map(|m| m.id.clone()).unwrap_or_default();
        }
        config::validate_upstream_url(&saved.base_url, cfg.server.allow_insecure_lan)?;
        return Ok((saved.clone(), model));
    }
    let mut api = config::normalize_api_type(&req.api);
    if api.is_empty() {
        api = "anthropic-messages".into();
    }
    let mut auth_type = req.auth_type.trim().to_string();
    if auth_type == "siwc" {
        auth_type = "chatgpt-oauth".into();
    }
    if auth_type.is_empty() {
        auth_type = if api == "openai-compatible" || api == "openai-responses" { "bearer".into() } else { "apiKey".into() };
    }
    let mut base_url = req.base_url.trim().to_string();
    if auth_type == "chatgpt-oauth" {
        api = "openai-responses".into();
        if base_url.is_empty() {
            base_url = auth::DEFAULT_SIWC_RESOURCE_URL.into();
        }
    }
    let mut key = req.api_key.clone();
    if let Some(saved) = saved.filter(|_| is_masked_input(&key)) {
        key = saved.api_key.expose().to_string();
    } else if key.contains("••••") || key == "[REDACTED]" {
        anyhow::bail!("replace masked API key placeholder with a real key before testing");
    }
    let mut hdrs = BTreeMap::new();
    for (k, v) in &req.custom_headers {
        let mut v = v.clone();
        if is_masked_input(&v)
            && let Some(pv) = saved.and_then(|s| s.custom_headers.get(k))
        {
            v = pv.clone();
        }
        if !k.trim().is_empty() {
            hdrs.insert(k.clone(), v);
        }
    }
    let mut account_id = req.account_id.trim().to_string();
    if account_id.is_empty()
        && let Some(s) = saved
    {
        account_id = s.account_id.clone();
    }
    let prov = ProviderConfig { id: req.provider_id.clone(), base_url, api, auth_type, api_key: SecretString::new(&key), account_id, custom_headers: hdrs, ..Default::default() };
    config::validate_upstream_url(&prov.base_url, cfg.server.allow_insecure_lan)?;
    let mut model = req.model_id.trim().to_string();
    if model.is_empty() {
        model = saved.and_then(|s| s.models.first()).map(|m| m.id.clone()).unwrap_or_default();
    }
    Ok((prov, model))
}

fn ok_false(extra: Value) -> Response {
    let mut v = json!({"ok": false});
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    json_resp(StatusCode::OK, v)
}

/// Probe-only client: connectivity checks never follow redirects.
fn no_redirect_client() -> reqwest::Client {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10)).build().expect("client")
}

async fn discover_models(s: &Shared, req: Request) -> ApiResult {
    let r: ProviderActionReq = decode(req, 128 * 1024, "invalid request body").await?;
    let cfg = s.store.get();
    let (prov, _) = resolve_action_provider(&cfg, &r).map_err(|e| err_json(StatusCode::BAD_REQUEST, e.to_string()))?;
    let work = async {
        if prov.auth_type == "chatgpt-oauth" {
            // Mode-aware listing (Codex backend vs SIWC /models) with 401 refresh.
            return match s.siwc.fetch_models(&prov.account_id).await {
                Err(e) => ok_false(json!({"error": e.to_string()})),
                Ok((models, acc)) => {
                    let base = if acc.auth_mode == AUTH_MODE_CODEX { s.siwc.codex_base_url() } else { s.siwc.resource_url() };
                    let out: Vec<Value> = models.iter().map(|m| json!({"id": m.id, "name": m.name})).collect();
                    json_resp(StatusCode::OK, json!({"ok": true, "endpoint": format!("{}/models", base.trim_end_matches('/')), "models": out}))
                }
            };
        }
        let endpoint = build_models_list_url(&prov.base_url);
        let mut rb = no_redirect_client().get(&endpoint).headers(provider_headers(&prov));
        if prov.api == "anthropic-messages" {
            rb = rb.header("anthropic-version", ANTHROPIC_VERSION_HEADER);
        }
        let resp = match rb.send().await {
            Ok(r) => r,
            Err(e) => return ok_false(json!({"error": redact_provider_secrets(&format!("{e:#}"), &prov)})),
        };
        let status = resp.status().as_u16();
        let body = resp.bytes().await.unwrap_or_default();
        let body = &body[..body.len().min(2 << 20)];
        if status >= 400 {
            let msg = redact_provider_secrets(String::from_utf8_lossy(body).trim(), &prov);
            return ok_false(json!({"error": format!("HTTP {status}: {}", protocol::truncate(&msg, 260))}));
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Item {
            id: String,
            display_name: String,
            name: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Parsed {
            data: Vec<Item>,
            models: Vec<Item>,
        }
        let Ok(parsed) = crate::jsonutil::from_slice_lenient::<Parsed>(body) else {
            return ok_false(json!({"error": "upstream /models did not return JSON"}));
        };
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for m in &parsed.data {
            let id = m.id.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let name = [m.display_name.trim(), m.name.trim(), id].into_iter().find(|s| !s.is_empty()).unwrap_or(id);
            out.push(json!({"id": id, "name": name}));
        }
        for m in &parsed.models {
            let id = if m.id.trim().is_empty() { m.name.trim() } else { m.id.trim() };
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let name = if m.name.trim().is_empty() { id } else { m.name.trim() };
            out.push(json!({"id": id, "name": name}));
        }
        json_resp(StatusCode::OK, json!({"ok": true, "endpoint": endpoint, "models": out}))
    };
    Ok(tokio::time::timeout(Duration::from_secs(15), work).await.unwrap_or_else(|_| ok_false(json!({"error": "timed out listing models"}))))
}

/// Fills bearer credentials for probe actions; returns ChatGPT token info so
/// Codex-backend accounts get the right endpoint and headers.
async fn hydrate_action_auth(s: &Shared, prov: &mut ProviderConfig) -> anyhow::Result<Option<TokenInfo>> {
    if prov.auth_type == "chatgpt-oauth" {
        let ti = s.siwc.token_for_account(&prov.account_id).await?;
        prov.auth_type = "bearer".into();
        prov.api_key = SecretString::new(&ti.access_token);
        if prov.base_url.trim().is_empty() {
            prov.base_url = if ti.auth_mode == AUTH_MODE_CODEX { auth::DEFAULT_CODEX_BASE_URL.into() } else { auth::DEFAULT_SIWC_RESOURCE_URL.into() };
        }
        return Ok(Some(ti));
    }
    if (prov.api == "openai-compatible" || prov.api == "openai-responses") && prov.auth_type.is_empty() {
        prov.auth_type = "bearer".into();
    }
    Ok(None)
}

async fn provider_probe(prov: &ProviderConfig, endpoint: &str, payload: &Value, ti: Option<&TokenInfo>) -> (u16, i64, Vec<u8>, Option<String>) {
    let mut rb = no_redirect_client().post(endpoint).headers(provider_headers(prov)).header(header::CONTENT_TYPE, "application/json").body(serde_json::to_vec(payload).unwrap_or_default());
    if prov.api == "anthropic-messages" {
        rb = rb.header("anthropic-version", ANTHROPIC_VERSION_HEADER);
    }
    if let Some(ti) = ti.filter(|t| t.auth_mode == AUTH_MODE_CODEX) {
        rb = rb.header(header::ACCEPT, "text/event-stream");
        let model = payload.get("model").and_then(Value::as_str).unwrap_or("");
        rb = auth::apply_codex_headers(rb, &ti.chatgpt_account_id, &derive_prompt_cache_key(&prov.id, model));
    }
    let start = Instant::now();
    let res = rb.send().await;
    let latency = start.elapsed().as_millis() as i64;
    match res {
        Err(e) => (0, latency, vec![], Some(redact_provider_secrets(&format!("{e:#}"), prov))),
        Ok(r) => {
            let status = r.status().as_u16();
            let b = r.bytes().await.unwrap_or_default();
            (status, latency, b[..b.len().min(256 * 1024)].to_vec(), None)
        }
    }
}

fn http_error_msg(status: u16, body: &[u8], prov: &ProviderConfig, is_siwc: bool) -> String {
    let msg = if is_siwc {
        auth::format_siwc_error(status, body).to_string()
    } else {
        let m = redact_provider_secrets(String::from_utf8_lossy(body).trim(), prov);
        protocol::truncate(&m, 300).to_string()
    };
    format!("HTTP {status}: {msg}")
}

async fn test_provider(s: &Shared, req: Request) -> ApiResult {
    let r: ProviderActionReq = decode(req, 128 * 1024, "invalid request body").await?;
    let cfg = s.store.get();
    let (prov, model_id) = resolve_action_provider(&cfg, &r).map_err(|e| {
        let st = if e.to_string() == "provider not found" { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
        err_json(st, e.to_string())
    })?;
    if model_id.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "add or select at least one model ID before probing"));
    }
    let work = async {
        let is_siwc = prov.auth_type == "chatgpt-oauth";
        let mut pc = prov.clone();
        let ti = match hydrate_action_auth(s, &mut pc).await {
            Ok(t) => t,
            Err(e) => return ok_false(json!({"providerId": prov.id, "modelId": model_id, "error": e.to_string()})),
        };
        let is_codex = ti.as_ref().is_some_and(|t| t.auth_mode == AUTH_MODE_CODEX);
        let msg = json!([{"role": "user", "content": "Reply with exactly: OK"}]);
        let (endpoint, payload) = match prov.api.as_str() {
            "openai-compatible" => (build_openai_chat_url(&pc.base_url), json!({"model": model_id, "max_completion_tokens": 32, "messages": msg})),
            "openai-responses" => {
                let mut p = json!({"model": model_id, "store": false, "stream": false, "input": msg});
                if !is_siwc {
                    p["max_output_tokens"] = json!(32);
                }
                let mut ep = build_openai_responses_url(&pc.base_url);
                if is_codex {
                    ep = s.siwc.codex_responses_url();
                    p["stream"] = json!(true);
                    p["instructions"] = json!("You are a helpful coding assistant.");
                    p["input"] = json!([{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Reply with exactly: OK"}]}]);
                }
                (ep, p)
            }
            _ => (build_anthropic_messages_url(&pc.base_url), json!({"model": model_id, "max_tokens": 32, "messages": msg})),
        };
        let (status, latency, body, err) = provider_probe(&pc, &endpoint, &payload, ti.as_ref()).await;
        if let Some(e) = err {
            return ok_false(json!({"providerId": prov.id, "modelId": model_id, "latencyMs": latency, "error": e}));
        }
        if status >= 400 {
            return ok_false(json!({"providerId": prov.id, "modelId": model_id, "statusCode": status, "latencyMs": latency, "error": http_error_msg(status, &body, &pc, is_siwc)}));
        }
        let (mut id, mut in_tok, mut out_tok) = (String::new(), 0i64, 0i64);
        if is_codex {
            match protocol::collect_responses_sse(&body) {
                Err(e) => return ok_false(json!({"providerId": prov.id, "modelId": model_id, "statusCode": status, "latencyMs": latency, "error": e.to_string()})),
                Ok(obj) => {
                    id = obj.id.clone();
                    let u = protocol::responses::extract_responses_usage(&obj);
                    in_tok = u.input_tokens;
                    out_tok = u.output_tokens;
                }
            }
        } else if let Ok(v) = serde_json::from_slice::<Value>(&body) {
            id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let u = v.get("usage").cloned().unwrap_or(Value::Null);
            let n = |k: &str| u.get(k).and_then(Value::as_i64).unwrap_or(0);
            in_tok = if n("input_tokens") != 0 { n("input_tokens") } else { n("prompt_tokens") };
            out_tok = if n("output_tokens") != 0 { n("output_tokens") } else { n("completion_tokens") };
        }
        json_resp(
            StatusCode::OK,
            json!({"ok": true, "providerId": prov.id, "modelId": model_id, "statusCode": status, "latencyMs": latency, "responseId": id, "inputTokens": in_tok, "outputTokens": out_tok}),
        )
    };
    Ok(tokio::time::timeout(Duration::from_secs(20), work).await.unwrap_or_else(|_| ok_false(json!({"error": "probe timed out"}))))
}

fn ping_request() -> GeminiRequest {
    serde_json::from_value(json!({
        "tools": [{"functionDeclarations": [{
            "name": "ping_check",
            "description": "Echo back a short status check message.",
            "parameters": {"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]},
        }]}],
        "toolConfig": {"functionCallingConfig": {"mode": "ANY", "allowedFunctionNames": ["ping_check"]}},
        "contents": [{"role": "user", "parts": [{"text": "Call the ping_check tool with message \"ok\"."}]}],
    }))
    .expect("static ping request")
}

/// Verifies end-to-end Antigravity-style function calling for one model.
async fn test_tools(s: &Shared, req: Request) -> ApiResult {
    let r: ProviderActionReq = decode(req, 128 * 1024, "invalid request body").await?;
    let cfg = s.store.get();
    let (prov, model_id) = resolve_action_provider(&cfg, &r).map_err(|e| err_json(StatusCode::BAD_REQUEST, e.to_string()))?;
    if model_id.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "add or select at least one model ID before testing tools"));
    }
    let work = async {
        let is_siwc = prov.auth_type == "chatgpt-oauth";
        let mut pc = prov.clone();
        let ti = match hydrate_action_auth(s, &mut pc).await {
            Ok(t) => t,
            Err(e) => return ok_false(json!({"providerId": prov.id, "modelId": model_id, "error": e.to_string()})),
        };
        let is_codex = ti.as_ref().is_some_and(|t| t.auth_mode == AUTH_MODE_CODEX);
        let official = is_siwc || is_official_openai_base(&pc.base_url);
        let g_req = ping_request();
        let t_opts = protocol::TranslateOptions {
            model: ModelConfig { id: model_id.clone(), supports_tools: true, max_tokens: 1024, default_max_out: 1024, ..Default::default() },
            stream: false,
            ..Default::default()
        };
        let built: anyhow::Result<(String, Value)> = (|| {
            Ok(match prov.api.as_str() {
                "openai-compatible" => (build_openai_chat_url(&pc.base_url), serde_json::to_value(protocol::gemini_to_openai(&g_req, &t_opts)?)?),
                "openai-responses" => {
                    let ep = if is_codex { s.siwc.codex_responses_url() } else { build_openai_responses_url(&pc.base_url) };
                    let o = protocol::ResponsesOptions { base: t_opts.clone(), official_openai: official, subscription: is_siwc && !is_codex, codex_backend: is_codex };
                    (ep, serde_json::to_value(protocol::gemini_to_responses(&g_req, &o)?)?)
                }
                _ => (build_anthropic_messages_url(&pc.base_url), serde_json::to_value(protocol::gemini_to_anthropic(&g_req, &t_opts)?)?),
            })
        })();
        let (endpoint, payload) = match built {
            Ok(b) => b,
            Err(e) => return ok_false(json!({"error": e.to_string()})),
        };
        let (status, latency, body, err) = provider_probe(&pc, &endpoint, &payload, ti.as_ref()).await;
        if let Some(e) = err {
            return ok_false(json!({"providerId": prov.id, "modelId": model_id, "latencyMs": latency, "error": e}));
        }
        if status >= 400 {
            return ok_false(json!({"providerId": prov.id, "modelId": model_id, "statusCode": status, "latencyMs": latency, "error": http_error_msg(status, &body, &pc, is_siwc)}));
        }
        let mut parse_err: Option<String> = None;
        let g_resp: Option<GeminiResponse> = match prov.api.as_str() {
            "openai-compatible" => crate::jsonutil::from_slice_lenient::<protocol::OpenAIResponse>(&body).ok().and_then(|o| match protocol::validate_openai_unary(&o) {
                Ok(()) => Some(protocol::openai_unary_to_gemini(&o, &model_id).0),
                Err(e) => {
                    parse_err = Some(e.to_string());
                    None
                }
            }),
            "openai-responses" => {
                let obj = if is_codex {
                    protocol::collect_responses_sse(&body).map_err(|e| e.to_string())
                } else {
                    crate::jsonutil::from_slice_lenient::<protocol::ResponsesObject>(&body).map_err(|e| e.to_string())
                };
                let official = if is_codex { true } else { official };
                match obj.and_then(|o| protocol::responses_unary_to_gemini(&o, &model_id, official, &protocol::DEFAULT_REPLAY_CACHE).map_err(|e| e.to_string())) {
                    Ok((g, _)) => Some(g),
                    Err(e) => {
                        if is_codex {
                            parse_err = Some(e);
                        }
                        None
                    }
                }
            }
            _ => crate::jsonutil::from_slice_lenient::<protocol::AnthropicResponse>(&body).ok().map(|a| protocol::anthropic_unary_to_gemini(&a, &model_id, None).0),
        };
        let tool_name = g_resp.iter().flat_map(|g| g.candidates.iter()).filter_map(|c| c.content.as_ref()).flat_map(|c| c.parts.iter()).find_map(|p| p.function_call.as_ref().map(|f| f.name.clone()));
        let called = tool_name.is_some();
        let error = if called { String::new() } else { parse_err.unwrap_or_else(|| "upstream accepted request but did not emit a tool call".into()) };
        json_resp(
            StatusCode::OK,
            json!({"ok": called, "toolCalled": called, "toolName": tool_name.unwrap_or_default(), "providerId": prov.id, "modelId": model_id, "statusCode": status, "latencyMs": latency, "error": error}),
        )
    };
    Ok(tokio::time::timeout(Duration::from_secs(25), work).await.unwrap_or_else(|_| ok_false(json!({"error": "tool test timed out"}))))
}

const LOCAL_RUNTIMES: &[(&str, &str, &str)] = &[
    ("ollama", "Ollama (Local)", "http://127.0.0.1:11434/v1"),
    ("lmstudio", "LM Studio (Local)", "http://127.0.0.1:1234/v1"),
    ("vllm", "vLLM (Local)", "http://127.0.0.1:8000/v1"),
    ("llamacpp", "llama.cpp (Local)", "http://127.0.0.1:8080/v1"),
];

/// A local OpenAI-compatible runtime that answered on its default port.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRuntime {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api: String,
    pub models: Vec<String>,
}

/// Probes Ollama, LM Studio, vLLM and llama.cpp on loopback in parallel.
pub async fn probe_local_runtimes() -> Vec<LocalRuntime> {
    let client = reqwest::Client::builder().timeout(Duration::from_millis(450)).redirect(reqwest::redirect::Policy::none()).no_proxy().build().expect("client");
    let probes = LOCAL_RUNTIMES.iter().map(|&(id, name, base)| {
        let client = client.clone();
        async move {
            let resp = client.get(format!("{base}/models")).send().await.ok()?;
            if resp.status().as_u16() >= 400 {
                return None;
            }
            let b = resp.bytes().await.ok()?;
            let v: Value = serde_json::from_slice(&b[..b.len().min(512 * 1024)]).ok()?;
            let models: Vec<String> = v
                .get("data")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|m| m.get("id").and_then(Value::as_str)).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect())
                .unwrap_or_default();
            Some(LocalRuntime { id: id.into(), name: name.into(), base_url: base.into(), api: "openai-compatible".into(), models })
        }
    });
    futures_util::future::join_all(probes).await.into_iter().flatten().collect()
}

async fn detect_local() -> Response {
    json_resp(StatusCode::OK, json!({"ok": true, "runtimes": probe_local_runtimes().await}))
}

fn chatgpt_accounts(s: &Shared) -> ApiResult {
    let accounts = s.siwc.list().map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(json_resp(StatusCode::OK, json!({"ok": true, "accounts": accounts, "pool": s.siwc.pool_config().unwrap_or_default(), "signIn": s.siwc.sign_in_status()})))
}

/// Starts OAuth in the background and returns at once; clients poll
/// /chatgpt/signin/status (the flow allows 10 minutes).
async fn chatgpt_sign_in(s: &Shared, req: Request) -> ApiResult {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct B {
        account_id: String,
        reconsent: bool,
        mode: String,
    }
    let b: B = decode_optional(req).await;
    let mut mode = b.mode.trim().to_lowercase();
    if mode.is_empty() {
        mode = AUTH_MODE_CODEX.into();
    }
    match s.siwc.begin_sign_in(b.account_id.trim(), b.reconsent, &mode, None) {
        Ok(st) => Ok(json_resp(StatusCode::ACCEPTED, json!({"ok": true, "status": st}))),
        Err(e) => Ok(json_resp(StatusCode::CONFLICT, json!({"ok": false, "conflict": true, "error": e.to_string(), "status": s.siwc.sign_in_status()}))),
    }
}

async fn chatgpt_models(s: &Shared, req: Request) -> ApiResult {
    let b: AccountBody = decode_optional(req).await;
    let r = tokio::time::timeout(Duration::from_secs(20), s.siwc.fetch_models(b.account_id.trim())).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out fetching models")));
    Ok(match r {
        Err(e) => ok_false(json!({"error": e.to_string()})),
        Ok((models, acc)) => {
            let base = if acc.auth_mode == AUTH_MODE_CODEX { auth::DEFAULT_CODEX_BASE_URL } else { auth::DEFAULT_SIWC_RESOURCE_URL };
            json_resp(StatusCode::OK, json!({"ok": true, "authMode": acc.auth_mode, "account": acc, "baseUrl": base, "models": models}))
        }
    })
}

async fn chatgpt_usage(s: &Shared, req: Request) -> ApiResult {
    let q: Vec<(String, String)> = req.uri().query().map(|q| url::form_urlencoded::parse(q.as_bytes()).into_owned().collect()).unwrap_or_default();
    let qv = |k: &str| q.iter().find(|(qk, _)| qk == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let mut force = qv("force") == "1" || qv("force").eq_ignore_ascii_case("true");
    let mut account_id = qv("accountId").trim().to_string();
    if req.method() == Method::POST {
        #[derive(Deserialize, Default)]
        #[serde(default, rename_all = "camelCase")]
        struct B {
            force: bool,
            account_id: String,
        }
        let b: B = decode_optional(req).await;
        force |= b.force;
        if !b.account_id.trim().is_empty() {
            account_id = b.account_id.trim().to_string();
        }
    }
    let timeout = Duration::from_secs(15);
    if !account_id.is_empty() {
        let u = tokio::time::timeout(timeout, s.siwc.fetch_account_usage(&account_id, force)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out fetching usage")));
        return match u {
            Ok(u) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "accounts": [u]}))),
            Err(e) => Err(err_json(StatusCode::BAD_REQUEST, e.to_string())),
        };
    }
    match tokio::time::timeout(timeout, s.siwc.fetch_all_chatgpt_usage(force)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out fetching usage"))) {
        Ok(accounts) => Ok(json_resp(StatusCode::OK, json!({"ok": true, "accounts": accounts}))),
        Err(e) => Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

/// Live request events as SSE, with a 15s keep-alive comment.
fn live_events(s: &Shared) -> Response {
    let mut rx = s.telemetry.subscribe();
    let (tx, out) = tokio::sync::mpsc::channel::<Result<bytes::Bytes, std::io::Error>>(64);
    tokio::spawn(async move {
        if tx.send(Ok(bytes::Bytes::from_static(b": connected\n\n"))).await.is_err() {
            return;
        }
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;
        loop {
            let chunk = tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(ev) => match serde_json::to_string(&ev) {
                        Ok(j) => format!("event: request\ndata: {j}\n\n"),
                        Err(_) => continue,
                    },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return,
                },
                _ = ticker.tick() => ": ping\n\n".to_string(),
                _ = tx.closed() => return,
            };
            if tx.send(Ok(chunk.into())).await.is_err() {
                return;
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(out)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp
}
