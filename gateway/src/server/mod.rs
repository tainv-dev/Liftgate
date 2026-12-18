//! Loopback HTTP server: Gemini wire proxy, CloudCode/AICode passthrough with
//! catalog injection, and the protected admin API used by Liftgate Studio.

mod api;

pub use api::probe_local_runtimes;
mod cloudcode;
mod icons;
mod proxy;
mod wake;

use crate::auth::SiwcManager;
use crate::config::{self, Store};
use crate::router::Guard;
use crate::telemetry;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct AppState {
    pub store: Arc<Store>,
    pub guard: Guard,
    pub telemetry: Arc<telemetry::Store>,
    pub siwc: Arc<SiwcManager>,
    pub http: reqwest::Client,
    pub cloud_code: cloudcode::CloudCodeClient,
    pub started_at: Instant,
    /// Host paths for Antigravity settings sync (sandboxed in tests).
    pub env: crate::antigravity::HostEnv,
    /// Fired by `POST /api/v1/shutdown` (`liftgate stop`).
    pub shutdown: Arc<tokio::sync::Notify>,
    header_timeout: Duration,
}

pub type Shared = Arc<AppState>;

/// Upstream client: no overall timeout (long streams must survive), a
/// response-header timeout applied per request, and a redirect policy that
/// never lets credentials follow a redirect to another host.
fn build_http_client(store: Arc<Store>) -> reqwest::Client {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("stopped after 3 redirects");
        }
        let allow_lan = store.get().server.allow_insecure_lan;
        if let Err(e) = config::validate_upstream_url(attempt.url().as_str(), allow_lan) {
            let msg = format!("blocked unsafe redirect target {:?}: {e}", attempt.url().host_str().unwrap_or(""));
            return attempt.error(msg);
        }
        let first = attempt.previous().first().cloned();
        if let Some(first) = first {
            let same_host =
                first.host_str().map(str::to_ascii_lowercase) == attempt.url().host_str().map(str::to_ascii_lowercase) && first.port_or_known_default() == attempt.url().port_or_known_default();
            if !same_host {
                // Custom auth headers (x-api-key, tokens) cannot be stripped
                // per redirect here, so cross-host redirects are refused.
                let msg = format!("blocked cross-host redirect to {:?}", attempt.url().host_str().unwrap_or(""));
                return attempt.error(msg);
            }
        }
        attempt.follow()
    });
    reqwest::Client::builder().redirect(policy).pool_max_idle_per_host(16).pool_idle_timeout(Duration::from_secs(90)).connect_timeout(Duration::from_secs(20)).build().expect("http client")
}

impl AppState {
    pub fn new(store: Arc<Store>, tel: Arc<telemetry::Store>, env: crate::antigravity::HostEnv) -> Shared {
        let cfg = store.get();
        let header_timeout = Duration::from_secs(if cfg.server.upstream_timeout > 0 { cfg.server.upstream_timeout as u64 } else { 120 });
        let guard = Guard::new(cfg.guardrails.clone());
        let g2 = guard.clone();
        store.on_change(move |next| g2.update_config(next.guardrails.clone()));
        let accounts = crate::auth::default_chatgpt_accounts_path(store.path().parent().unwrap_or(std::path::Path::new(".")));
        Arc::new(Self {
            http: build_http_client(store.clone()),
            store,
            guard,
            telemetry: tel,
            siwc: Arc::new(SiwcManager::new(accounts)),
            cloud_code: cloudcode::CloudCodeClient::new(),
            started_at: Instant::now(),
            env,
            shutdown: Arc::new(tokio::sync::Notify::new()),
            header_timeout,
        })
    }

    #[cfg(test)]
    pub fn with_siwc(mut self: Shared, siwc: Arc<SiwcManager>) -> Shared {
        Arc::get_mut(&mut self).expect("unshared state").siwc = siwc;
        self
    }

    pub fn listen_addr(&self) -> String {
        let cfg = self.store.get();
        let host = if cfg.server.host.is_empty() { config::DEFAULT_LISTEN_HOST.to_string() } else { cfg.server.host.clone() };
        let port = if cfg.server.port == 0 { config::DEFAULT_LISTEN_PORT as i64 } else { cfg.server.port };
        if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
    }

    /// Sends with the response-header timeout (first byte), not a total one.
    pub(crate) async fn send(&self, rb: reqwest::RequestBuilder) -> anyhow::Result<reqwest::Response> {
        match tokio::time::timeout(self.header_timeout, rb.send()).await {
            Ok(r) => Ok(r?),
            Err(_) => anyhow::bail!("timeout awaiting response headers"),
        }
    }

    pub(crate) fn uptime_sec(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

pub fn router(state: Shared) -> axum::Router {
    axum::Router::new().fallback(dispatch).with_state(state)
}

/// Serves on a bound listener until the shutdown future resolves or
/// `POST /api/v1/shutdown` arrives.
pub async fn serve_on(listener: tokio::net::TcpListener, state: Shared, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    let notify = state.shutdown.clone();
    let stop = async move {
        tokio::select! {
            _ = shutdown => {}
            _ = notify.notified() => {}
        }
    };
    let waker = wake::spawn_wake_loop(state.clone());
    let remover = spawn_plugin_removal_loop(state.clone());
    let res = axum::serve(listener, router(state)).with_graceful_shutdown(stop).await;
    waker.abort();
    remover.abort();
    res?;
    Ok(())
}

/// Finishes a plugin removal requested from Studio once Antigravity has
/// released the plugin folder.
fn spawn_plugin_removal_loop(s: Shared) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match crate::antigravity::plugin::finish_pending_removal(&s.env.home) {
                Ok(Some(r)) => eprintln!("[liftgate] removed the Liftgate Studio plugin ({} folder(s))", r.removed.len()),
                Ok(None) => {}
                Err(e) => eprintln!("[liftgate] plugin removal failed: {e:#}"),
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    })
}

async fn dispatch(State(s): State<Shared>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    if path == "/healthz" {
        return json_resp(StatusCode::OK, json!({"ok": true, "uptimeSec": s.uptime_sec()}));
    }
    if let Some(route) = path.strip_prefix("/api/v1/") {
        return api::handle(s, route.to_string(), req).await;
    }
    if path.starts_with("/v1beta/") || path.starts_with("/v1/") || path == "/models" || path.starts_with("/models/") {
        return proxy::handle_gemini_proxy(s, req).await;
    }
    if cloudcode::is_cloud_code_path(&path) {
        return cloudcode::handle_cloud_code(s, req).await;
    }
    if cloudcode::is_ai_code_path(&path) {
        return cloudcode::handle_ai_code(s, req).await;
    }
    if path == "/" {
        return json_resp(StatusCode::OK, json!({"ok": true, "service": "liftgate", "ui": "Use the Liftgate Studio plugin inside Antigravity (or CLI liftgate)", "health": "/healthz"}));
    }
    (StatusCode::NOT_FOUND, "404 page not found\n").into_response()
}

pub(crate) fn json_resp(status: StatusCode, v: impl serde::Serialize) -> Response {
    // Go's encoder escapes <, > and & — keep that for the Studio UI.
    let mut b = serde_json::to_value(&v).map(|v| crate::jsonutil::to_html_safe_json(&v)).unwrap_or_else(|_| "{}".into()).into_bytes();
    b.push(b'\n');
    (status, [(header::CONTENT_TYPE, HeaderValue::from_static("application/json"))], b).into_response()
}

pub(crate) fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    json_resp(status, json!({"error": msg.into()}))
}

pub(crate) fn gemini_error(status: StatusCode, msg: &str) -> Response {
    let s = match status.as_u16() {
        400 => "INVALID_ARGUMENT",
        401 | 403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        429 => "RESOURCE_EXHAUSTED",
        502..=504 => "UNAVAILABLE",
        _ => "INTERNAL",
    };
    json_resp(status, json!({"error": {"code": status.as_u16(), "message": msg, "status": s}}))
}

pub(crate) fn is_loopback_hostname(h: &str) -> bool {
    let h = h.trim().to_ascii_lowercase();
    let h = h.trim_start_matches('[').trim_end_matches(']');
    h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub(crate) fn is_allowed_loopback_host(host_header: &str) -> bool {
    let raw = host_header.trim();
    if raw.is_empty() {
        return false;
    }
    let host = if let Some(rest) = raw.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if raw.matches(':').count() == 1 {
        raw.split(':').next().unwrap_or("")
    } else {
        raw
    };
    is_loopback_hostname(host)
}

pub(crate) fn is_loopback_origin(origin: &str) -> bool {
    let l = origin.to_ascii_lowercase();
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|p| l.starts_with(p)) || ["http://127.0.0.1", "http://localhost", "http://[::1]"].contains(&l.as_str())
}

fn header_str(h: &HeaderMap, k: impl header::AsHeaderName) -> &str {
    h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").trim()
}

/// Blocks DNS rebinding (Host), cross-site browser requests (Sec-Fetch-Site,
/// Origin) and non-JSON writes; returns the CORS origin to echo when allowed.
pub(crate) fn protect_admin(method: &Method, headers: &HeaderMap) -> Result<Option<String>, Response> {
    if !is_allowed_loopback_host(header_str(headers, header::HOST)) {
        return Err(err_json(StatusCode::FORBIDDEN, "non-loopback Host header blocked for security"));
    }
    if header_str(headers, "sec-fetch-site").eq_ignore_ascii_case("cross-site") {
        return Err(err_json(StatusCode::FORBIDDEN, "cross-site admin API request blocked for security"));
    }
    let origin = header_str(headers, header::ORIGIN);
    if !origin.is_empty() && !is_loopback_origin(origin) {
        return Err(err_json(StatusCode::FORBIDDEN, "cross-origin admin API request blocked for security"));
    }
    if [Method::POST, Method::PUT, Method::PATCH, Method::DELETE].contains(method) {
        let ct = header_str(headers, header::CONTENT_TYPE).to_ascii_lowercase();
        if !ct.is_empty() && !ct.starts_with("application/json") {
            return Err(err_json(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Content-Type must be application/json"));
        }
    }
    Ok((!origin.is_empty()).then(|| origin.to_string()))
}

pub(crate) async fn read_body(body: Body, limit: usize) -> Result<bytes::Bytes, Response> {
    axum::body::to_bytes(body, limit).await.map_err(|_| err_json(StatusCode::BAD_REQUEST, "failed to read request body"))
}

pub(crate) fn redact_provider_secrets(input: &str, p: &config::ProviderConfig) -> String {
    let extra: Vec<config::SecretString> = p.custom_headers.values().filter(|v| v.trim().len() >= 6).map(config::SecretString::new).collect();
    let mut secrets: Vec<&config::SecretString> = vec![&p.api_key];
    secrets.extend(extra.iter());
    config::redact_text(input, &secrets)
}

/// Custom headers first, then the auth header, so configured auth wins.
pub(crate) fn provider_headers(p: &config::ProviderConfig) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in &p.custom_headers {
        let k = k.trim();
        if k.is_empty() || k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if let (Ok(name), Ok(val)) = (http::HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            h.insert(name, val);
        }
    }
    let key = p.api_key.expose();
    if !key.is_empty() {
        match p.auth_type.as_str() {
            "bearer" => {
                if let Ok(v) = HeaderValue::from_str(&format!("Bearer {key}")) {
                    h.insert(header::AUTHORIZATION, v);
                }
            }
            "none" => {}
            _ => {
                if let Ok(v) = HeaderValue::from_str(key) {
                    h.insert("x-api-key", v);
                }
            }
        }
    }
    h
}

#[cfg(test)]
mod tests;
