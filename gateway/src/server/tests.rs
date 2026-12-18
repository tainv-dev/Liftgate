use super::proxy::*;
use super::*;
use crate::auth::{AUTH_MODE_CODEX, Account, CODEX_OAUTH_CLIENT_ID};
use crate::config::{ModelConfig, ProviderConfig, SecretString, ThinkingConfig};
use axum::routing::{any, post};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn sandbox_env(dir: &tempfile::TempDir) -> crate::antigravity::HostEnv {
    crate::antigravity::HostEnv {
        home: dir.path().join("home"),
        config_dir: dir.path().join("cfg"),
        appdata: Some(dir.path().join("appdata")),
        xdg_config_home: Some(dir.path().join("xdg")),
        shell: "/bin/bash".into(),
        zdotdir: None,
        windows: false,
        macos: false,
        user_env: crate::antigravity::UserEnv::File(dir.path().join("user-env.json")),
    }
}

async fn spawn(app: axum::Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

struct TestServer {
    base: String,
    state: Shared,
    _dir: tempfile::TempDir,
}

async fn start(providers: Vec<ProviderConfig>, tweak: impl FnOnce(&mut crate::config::Config), siwc: impl FnOnce(&mut crate::auth::SiwcManager)) -> TestServer {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(Some(dir.path().join("config.json"))).unwrap();
    let mut cfg = store.get();
    cfg.providers = providers;
    config::auto_configure_smart_routing(&mut cfg);
    tweak(&mut cfg);
    store.save(cfg).unwrap();
    let tel = telemetry::Store::new(Some(dir.path().join("data")));
    let mut mgr = crate::auth::SiwcManager::new(crate::auth::default_chatgpt_accounts_path(dir.path()));
    siwc(&mut mgr);
    let state = AppState::new(store, tel, sandbox_env(&dir)).with_siwc(Arc::new(mgr));
    let base = spawn(router(state.clone())).await;
    TestServer { base, state, _dir: dir }
}

impl TestServer {
    /// Streaming requests record telemetry after the body ends.
    async fn wait_requests(&self, n: i64) -> crate::telemetry::Summary {
        for _ in 0..100 {
            let s = self.state.telemetry.summary(10);
            if s.total_requests >= n {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.state.telemetry.summary(10)
    }
}

fn anthropic_mock() -> axum::Router {
    axum::Router::new().route(
        "/v1/messages",
        post(|headers: HeaderMap, body: bytes::Bytes| async move {
            if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("sk-secret-unit-test") {
                return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
            }
            let req: Value = serde_json::from_slice(&body).unwrap();
            let model = req["model"].as_str().unwrap_or("").to_string();
            if req["stream"].as_bool() == Some(true) {
                let sse = format!(
                    "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg_s1\",\"usage\":{{\"input_tokens\":50,\"cache_read_input_tokens\":40}}}}}}\n\n\
event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\"}}}}\n\n\
event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"Hello from \"}}}}\n\n\
event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{model}\"}}}}\n\n\
event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":12}}}}\n\n\
event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
                );
                return ([(header::CONTENT_TYPE, "text/event-stream")], sse).into_response();
            }
            json_resp(
                StatusCode::OK,
                json!({"id":"msg_u1","type":"message","role":"assistant","model":model,"stop_reason":"end_turn",
                       "content":[{"type":"text","text":format!("Unary reply from {model}")}],
                       "usage":{"input_tokens":30,"output_tokens":10,"cache_read_input_tokens":20}}),
            )
        }),
    )
}

fn anthropic_provider(id: &str, base: &str, model: ModelConfig) -> ProviderConfig {
    ProviderConfig {
        id: id.into(),
        name: id.into(),
        enabled: true,
        api: "anthropic-messages".into(),
        base_url: base.into(),
        auth_type: "apiKey".into(),
        api_key: SecretString::new("sk-secret-unit-test"),
        models: vec![model],
        ..Default::default()
    }
}

fn model(id: &str, alias: &str, inputs: &[&str]) -> ModelConfig {
    ModelConfig {
        id: id.into(),
        alias: alias.into(),
        name: id.into(),
        enabled: true,
        inputs: inputs.iter().map(|s| s.to_string()).collect(),
        supports_tools: true,
        context_window: 1_000_000,
        max_tokens: 393_216,
        ..Default::default()
    }
}

#[tokio::test]
async fn end_to_end_gemini_to_anthropic_and_admin() {
    let up = spawn(anthropic_mock()).await;
    let ts = start(
        vec![
            anthropic_provider("minimax", &up, model("MiniMax-M3.1-Flash", "minimax-m3.1-flash", &["text"])),
            anthropic_provider("qwen", &up, model("qwen4-max", "qwen4-max", &["text", "image", "video"])),
        ],
        |_| {},
        |_| {},
    )
    .await;
    let c = reqwest::Client::new();

    // SSE stream on the fast tier.
    let r = c.post(format!("{}/v1beta/models/liftgate-fast:streamGenerateContent?alt=sse", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    let body = r.text().await.unwrap();
    assert!(body.starts_with("data: "), "{body}");
    assert!(body.contains("MiniMax-M3.1-Flash"), "{body}");

    // Non-SSE stream: JSON array framing.
    let r = c.post(format!("{}/v1beta/models/minimax-m3.1-flash:streamGenerateContent", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#).send().await.unwrap();
    let arr: Vec<Value> = r.json().await.unwrap();
    assert!(!arr.is_empty());

    // Unary multimodal request is rerouted to the image-capable model.
    let r = c
        .post(format!("{}/models/minimax-m3.1-flash:generateContent", ts.base))
        .body(r#"{"contents":[{"role":"user","parts":[{"text":"describe"},{"inlineData":{"mimeType":"image/png","data":"iVBORw0KGgo="}}]}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["x-liftgate-route"], "multimodal-reroute");
    assert_eq!(r.headers()["x-liftgate-model"], "qwen4-max");
    let g: Value = r.json().await.unwrap();
    assert!(g.to_string().contains("Unary reply from qwen4-max"));

    // countTokens is answered locally.
    let r: Value = c.post(format!("{}/v1beta/models/x:countTokens", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hello world"}]}]}"#).send().await.unwrap().json().await.unwrap();
    assert!(r["totalTokens"].as_i64().unwrap() > 0);

    // Model list.
    let r: Value = c.get(format!("{}/v1beta/models", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["models"][0]["name"], "models/minimax-m3.1-flash");

    // Admin API never leaks keys and blocks cross-origin writes.
    let cfg_body = c.get(format!("{}/api/v1/config", ts.base)).send().await.unwrap().text().await.unwrap();
    assert!(!cfg_body.contains("sk-secret-unit-test"));
    let r = c.put(format!("{}/api/v1/config", ts.base)).header("origin", "https://evil.example.com").body("{}").send().await.unwrap();
    assert_eq!(r.status(), 403);

    let root = c.get(format!("{}/", ts.base)).send().await.unwrap().text().await.unwrap();
    assert!(root.contains("liftgate"));
    assert_eq!(c.get(format!("{}/ui/", ts.base)).send().await.unwrap().status(), 404);

    let sum = ts.wait_requests(3).await;
    assert_eq!(sum.total_requests, 3);
}

#[tokio::test]
async fn admin_protection_rules() {
    let ts = start(vec![], |_| {}, |_| {}).await;
    let c = reqwest::Client::new();
    let u = format!("{}/api/v1/overview", ts.base);
    assert_eq!(c.get(&u).header("host", "evil.example.com").send().await.unwrap().status(), 403);
    assert_eq!(c.get(&u).header("sec-fetch-site", "cross-site").send().await.unwrap().status(), 403);
    let r = c.get(&u).header("origin", "http://localhost:5173").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["access-control-allow-origin"], "http://localhost:5173");
    let ov: Value = r.json().await.unwrap();
    assert_eq!(ov["endpoint"], "http://127.0.0.1:24180");
    assert_eq!(c.post(format!("{}/api/v1/metrics/reset", ts.base)).header("content-type", "text/plain").body("x").send().await.unwrap().status(), 415);
    assert_eq!(c.request(Method::OPTIONS, &u).send().await.unwrap().status(), 204);
    assert_eq!(c.post(&u).send().await.unwrap().status(), 405);
    assert_eq!(c.post(format!("{}/api/v1/breaker/reset", ts.base)).send().await.unwrap().status(), 200);
    // Settings sync goes to the sandboxed home, never the real one.
    let r: Value = c.post(format!("{}/api/v1/antigravity/sync", ts.base)).json(&json!({"action":"apply"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(ts._dir.path().join("home").exists());
}

#[test]
fn url_builders_and_path_parsing() {
    assert_eq!(build_anthropic_messages_url("https://api.anthropic.com"), "https://api.anthropic.com/v1/messages");
    assert_eq!(build_anthropic_messages_url("https://x/v1/"), "https://x/v1/messages");
    assert_eq!(build_openai_chat_url("https://openrouter.ai/api/v1"), "https://openrouter.ai/api/v1/chat/completions");
    assert_eq!(build_openai_chat_url("http://h:1234"), "http://h:1234/v1/chat/completions");
    assert_eq!(build_openai_responses_url("https://api.openai.com/v1"), "https://api.openai.com/v1/responses");
    assert_eq!(build_models_list_url("https://x/v1/messages"), "https://x/v1/models");
    assert_eq!(build_models_list_url("https://x/v1/chat/completions"), "https://x/v1/models");
    assert_eq!(build_models_list_url("https://x"), "https://x/v1/models");
    assert!(is_official_openai_base("https://api.openai.com/v1"));
    assert!(!is_official_openai_base("https://api.openai.com:8443/v1"));
    assert_eq!(parse_gemini_action_path("/v1beta/models/gemini-x:generateContent"), Some(("gemini-x".into(), "generateContent".into())));
    assert_eq!(parse_gemini_action_path("/models/accounts/fireworks/models/deepseek-v3:streamGenerateContent"), Some(("accounts/fireworks/models/deepseek-v3".into(), "streamGenerateContent".into())));
    assert_eq!(parse_gemini_action_path("/v1beta/models/x:embed"), None);
    assert_eq!(parse_gemini_action_path("/v1beta/models/:generateContent"), None);
    assert_eq!(derive_prompt_cache_key("p", "m").len(), "liftgate-".len() + 16);
    assert!(is_allowed_loopback_host("127.0.0.1:24180"));
    assert!(is_allowed_loopback_host("[::1]:24180"));
    assert!(is_allowed_loopback_host("localhost"));
    assert!(!is_allowed_loopback_host("127.0.0.1.evil.com"));
    assert!(!is_allowed_loopback_host(""));
}

// --- Codex (ChatGPT subscription) -----------------------------------------

fn codex_sse(text: &str) -> String {
    let t = serde_json::to_string(text).unwrap();
    format!(
        "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_c1\",\"model\":\"gpt-test\",\"status\":\"in_progress\"}}}}\n\n\
data: {{\"type\":\"response.output_text.delta\",\"delta\":{t}}}\n\n\
data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp_c1\",\"model\":\"gpt-test\",\"status\":\"completed\",\"output\":[{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":{t}}}]}}],\"usage\":{{\"input_tokens\":3,\"output_tokens\":2,\"total_tokens\":5}}}}}}\n\n\
data: [DONE]\n\n"
    )
}

#[derive(Default)]
struct Capture {
    payloads: Mutex<Vec<Value>>,
    auths: Mutex<Vec<String>>,
    hits: AtomicUsize,
}

fn codex_account(id: &str, token: &str, priority: i64) -> Account {
    Account {
        id: id.into(),
        subject: format!("sub-{id}"),
        client_id: CODEX_OAUTH_CLIENT_ID.into(),
        auth_mode: AUTH_MODE_CODEX.into(),
        chatgpt_account_id: format!("acct_{id}"),
        status: "connected".into(),
        active: priority == 0,
        sharing_enabled: true,
        priority,
        access_token: token.into(),
        refresh_token: format!("rt-{id}"),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        ..Default::default()
    }
}

fn codex_provider(model_id: &str) -> ProviderConfig {
    ProviderConfig {
        id: "chatgpt-sub".into(),
        name: "ChatGPT Subscription".into(),
        enabled: true,
        api: "openai-responses".into(),
        base_url: crate::auth::DEFAULT_CODEX_BASE_URL.into(),
        auth_type: "chatgpt-oauth".into(),
        source: "chatgpt".into(),
        models: vec![ModelConfig {
            id: model_id.into(),
            alias: model_id.into(),
            name: model_id.into(),
            enabled: true,
            inputs: vec!["text".into()],
            supports_tools: true,
            reasoning: true,
            thinking: ThinkingConfig { default_level: "low".into(), efforts: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"].map(String::from).to_vec(), ..Default::default() },
            context_window: 272_000,
            max_tokens: 128_000,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Codex mock: tokens listed in `limited` get a 429 usage-limit error,
/// everything else gets a streamed completion.
async fn codex_backend(cap: Arc<Capture>, limited: &'static [&'static str]) -> String {
    let app = axum::Router::new().route(
        "/responses",
        post(move |headers: HeaderMap, body: bytes::Bytes| {
            let cap = cap.clone();
            async move {
                cap.hits.fetch_add(1, Ordering::SeqCst);
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                cap.auths.lock().push(auth.clone());
                cap.payloads.lock().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                if headers.get("chatgpt-account-id").is_none() || headers.get("accept").and_then(|v| v.to_str().ok()) != Some("text/event-stream") {
                    return (StatusCode::BAD_REQUEST, "missing codex headers").into_response();
                }
                if limited.iter().any(|t| auth == format!("Bearer {t}")) {
                    return (StatusCode::TOO_MANY_REQUESTS, r#"{"error":{"type":"usage_limit_reached","resets_in_seconds":600}}"#).into_response();
                }
                ([(header::CONTENT_TYPE, "text/event-stream")], codex_sse("Astra says hi")).into_response()
            }
        }),
    );
    spawn(app).await
}

async fn codex_server(backend: &str, accounts: Vec<Account>) -> TestServer {
    // Refresh must fail fast in tests (no real issuer).
    codex_server_with_issuer(backend, accounts, "http://127.0.0.1:9").await
}

async fn codex_server_with_issuer(backend: &str, accounts: Vec<Account>, issuer: &str) -> TestServer {
    let (backend, issuer) = (backend.to_string(), issuer.to_string());
    let ts = start(
        vec![codex_provider("gpt-6.3-astra")],
        |c| {
            c.routing.fallback_enabled = false;
            c.guardrails.max_retries = 0;
        },
        move |m| {
            m.codex_base_url = backend;
            m.issuer = issuer;
        },
    )
    .await;
    ts.state
        .siwc
        .mutate_accounts(|a| {
            *a = accounts;
            Ok(())
        })
        .unwrap();
    ts
}

#[tokio::test]
async fn codex_unary_over_sse_with_astra_effort() {
    let cap = Arc::new(Capture::default());
    let backend = codex_backend(cap.clone(), &[]).await;
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 0)]).await;
    let r =
        reqwest::Client::new().post(format!("{}/v1beta/models/gpt-6.3-astra@ultra:generateContent", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-liftgate-account"], "a1");
    let g: Value = r.json().await.unwrap();
    assert!(g.to_string().contains("Astra says hi"), "{g}");
    let p = cap.payloads.lock()[0].clone();
    assert_eq!(p["model"], "gpt-6.3-astra");
    assert_eq!(p["stream"], true);
    assert_eq!(p["store"], false);
    // The backend rejects "ultra" as an effort (it is a Codex client mode).
    assert_eq!(p["reasoning"]["effort"], "max", "{p}");
    assert_eq!(cap.auths.lock()[0], "Bearer tok-a1");
    // Usage shows what was sent, not what was asked for.
    assert_eq!(ts.state.telemetry.summary(5).recent_requests[0].effort, "max");
}

#[tokio::test]
async fn codex_streaming_and_pool_429_failover() {
    let cap = Arc::new(Capture::default());
    let backend = codex_backend(cap.clone(), &["tok-a1"]).await;
    // Priority 0 means "unset" (1000 + index, as in Go), so explicit 1 < 2
    // makes a1 the first fill-first choice.
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 1), codex_account("a2", "tok-a2", 2)]).await;
    let r = reqwest::Client::new()
        .post(format!("{}/v1beta/models/gpt-6.3-astra:streamGenerateContent?alt=sse", ts.base))
        .body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-liftgate-account"], "a2");
    let body = r.text().await.unwrap();
    assert!(body.contains("Astra says hi"), "{body}");
    assert_eq!(cap.hits.load(Ordering::SeqCst), 2);
    // a1 is cooling down; the provider breaker is untouched.
    let accounts = ts.state.siwc.list().unwrap();
    let a1 = accounts.iter().find(|a| a.id == "a1").unwrap();
    assert!(serde_json::to_value(a1).unwrap().to_string().contains("usage limit"), "{:?}", a1);
    let health = ts.state.guard.snapshot(&["chatgpt-sub".into()]);
    assert_eq!(serde_json::to_value(&health).unwrap()[0]["state"], "closed");
}

#[tokio::test]
async fn codex_all_accounts_limited_returns_429() {
    let cap = Arc::new(Capture::default());
    let backend = codex_backend(cap.clone(), &["tok-a1", "tok-a2"]).await;
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 0), codex_account("a2", "tok-a2", 1)]).await;
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/gpt-6.3-astra:generateContent", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#).send().await.unwrap();
    assert_eq!(r.status(), 429);
    let e: Value = r.json().await.unwrap();
    assert_eq!(e["error"]["status"], "RESOURCE_EXHAUSTED");
    // Second request: pool is exhausted locally, no upstream call.
    let before = cap.hits.load(Ordering::SeqCst);
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/gpt-6.3-astra:generateContent", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#).send().await.unwrap();
    assert_eq!(r.status(), 429);
    assert_eq!(cap.hits.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn codex_provider_probe_and_tool_test() {
    let tool_sse = "data: {\"type\":\"response.created\",\"response\":{\"id\":\"r2\",\"status\":\"in_progress\"}}\n\n\
data: {\"type\":\"response.completed\",\"response\":{\"id\":\"r2\",\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"ping_check\",\"arguments\":\"{\\\"message\\\":\\\"ok\\\"}\"}],\"usage\":{\"input_tokens\":4,\"output_tokens\":3}}}\n\n";
    let app = axum::Router::new().route(
        "/responses",
        post(move |body: bytes::Bytes| async move {
            let v: Value = serde_json::from_slice(&body).unwrap();
            let s = if v.get("tools").is_some() { tool_sse.to_string() } else { codex_sse("OK") };
            ([(header::CONTENT_TYPE, "text/event-stream")], s)
        }),
    );
    let backend = spawn(app).await;
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 0)]).await;
    let c = reqwest::Client::new();
    let r: Value = c.post(format!("{}/api/v1/providers/test", ts.base)).json(&json!({"providerId":"chatgpt-sub"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["responseId"], "resp_c1");
    assert_eq!(r["inputTokens"], 3);
    let r: Value = c.post(format!("{}/api/v1/providers/test-tools", ts.base)).json(&json!({"providerId":"chatgpt-sub"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["toolCalled"], true, "{r}");
    assert_eq!(r["toolName"], "ping_check");
}

// --- CloudCode ---------------------------------------------------------------

fn catalog_cfg(unlock: bool) -> crate::config::Config {
    let mut c = crate::config::Config::default();
    c.providers.push(codex_provider("gpt-6.3-astra"));
    c.providers.push(ProviderConfig {
        id: "anthropic".into(),
        enabled: true,
        api: "anthropic-messages".into(),
        models: vec![ModelConfig { id: "claude-sonnet-api".into(), name: "Claude Sonnet (API)".into(), enabled: true, roles: vec!["executor".into()], ..Default::default() }],
        ..Default::default()
    });
    c.antigravity.unlock_orchestrator = unlock;
    c
}

#[test]
fn catalog_injection_grouped_and_flat() {
    let cfg = catalog_cfg(false);
    let mut doc =
        json!({"models": {"gemini-x": {"model": "MODEL_PLACEHOLDER_M334"}}, "groupedModels": {"g": {}}, "agentModelSorts": [{"displayName": "Recommended", "groups": [{"modelIds": ["gemini-x"]}]}]});
    cloudcode::inject_models_into_catalog(doc.as_object_mut().unwrap(), &cfg);
    let models = doc["models"].as_object().unwrap();
    let high = &models["liftgate/gpt-6.3-astra-high"];
    assert_eq!(high["modelUrl"], "gemini-api://gpt-6.3-astra@high");
    assert_eq!(high["maxTokens"], 272_000 + 128_000);
    assert_ne!(high["model"], "MODEL_PLACEHOLDER_M334");
    assert!(high["iconDetails"]["uri"].as_str().unwrap().starts_with("data:image/svg+xml;base64,"));
    // The model's own default (low) is selected and listed first.
    let group = &doc["groupedModels"]["liftgate/gpt-6.3-astra"];
    assert_eq!(group["defaultThinkingSuffix"], "low");
    let suffixes: Vec<&str> = group["supportedThinkingLevels"].as_array().unwrap().iter().map(|l| l["thinkingSuffix"].as_str().unwrap()).collect();
    // Ultra is sent upstream as Max, so it gets no entry of its own.
    assert_eq!(suffixes, ["low", "medium", "high", "xhigh", "max"]);
    assert!(!models.contains_key("liftgate/gpt-6.3-astra-ultra"));
    let xhigh = &models["liftgate/gpt-6.3-astra-xhigh"];
    assert_eq!(xhigh["modelUrl"], "gemini-api://gpt-6.3-astra@xhigh");
    assert_eq!(xhigh["displayName"], "gpt-6.3-astra (Extra)");
    assert_eq!(xhigh["thinkingLevel"], 4, "Antigravity only knows levels 1-4");
    let flat = &models["liftgate/claude-sonnet-api"];
    assert_eq!(flat["modelUrl"], "gemini-api://claude-sonnet-api");
    let ids = doc["agentModelSorts"][0]["groups"][0]["modelIds"].as_array().unwrap();
    assert_eq!(ids[0], "gemini-x");
    assert_eq!(ids[1], "liftgate/gpt-6.3-astra-low");
    assert!(!models.contains_key("gemini-pro-orchestrator"));
}

#[test]
fn catalog_keeps_every_model_when_slots_run_short() {
    assert_eq!(cloudcode::share_slots(&[5, 5, 1, 5], 9), vec![3, 3, 1, 2]);
    assert_eq!(cloudcode::share_slots(&[5, 1], 3), vec![2, 1]);
    assert_eq!(cloudcode::share_slots(&[3, 3, 3], 2), vec![1, 1, 0]);
    assert_eq!(cloudcode::share_slots(&[2, 0], 10), vec![2, 1]);

    // Eight models with five picker levels each want 40 slots; 31 are free.
    let mut cfg = crate::config::Config::default();
    let mut p = codex_provider("m0");
    let template = p.models[0].clone();
    p.models = (0..8)
        .map(|i| {
            let mut m = template.clone();
            m.thinking.efforts = ["low", "medium", "high", "xhigh", "max", "ultra"].map(String::from).to_vec();
            (m.id, m.alias, m.name) = (format!("m{i}"), format!("m{i}"), format!("m{i}"));
            m
        })
        .collect();
    p.models.push(ModelConfig { id: "flat".into(), name: "Flat".into(), enabled: true, ..Default::default() });
    cfg.providers.push(p);
    let mut doc = json!({"models": {"native": {"model": "MODEL_PLACEHOLDER_M340"}}, "groupedModels": {"g": {}}});
    cloudcode::inject_models_into_catalog(doc.as_object_mut().unwrap(), &cfg);
    let models = doc["models"].as_object().unwrap();
    let slots: std::collections::HashSet<&str> = models.values().map(|v| v["model"].as_str().unwrap()).collect();
    assert_eq!(slots.len(), models.len(), "no slot is used twice");
    assert_eq!(models.len(), 32, "all 31 free slots plus the native model");
    assert!(models.contains_key("liftgate/flat"), "the last model is not dropped");
    for i in 0..8 {
        let g = &doc["groupedModels"][format!("liftgate/m{i}")];
        let levels: Vec<&str> = g["supportedThinkingLevels"].as_array().unwrap().iter().map(|l| l["thinkingSuffix"].as_str().unwrap()).collect();
        assert!(levels.len() >= 3, "m{i}: {levels:?}");
        assert!(levels.contains(&"low"), "m{i} keeps its default level: {levels:?}");
        assert!(!levels.contains(&"max"), "the level furthest from the default goes first: {levels:?}");
        assert_eq!(g["defaultThinkingSuffix"], "low");
    }

    // Studio is told which levels the picker cannot show.
    let hidden = cloudcode::picker_hidden_levels(&cfg);
    assert!(!hidden.is_empty());
    assert!(hidden.iter().all(|h| h["model"] != "Flat"), "{hidden:?}");
    assert!(hidden.iter().all(|h| h["hidden"].as_array().unwrap().contains(&json!("max"))), "{hidden:?}");
    cfg.providers[0].models.truncate(3);
    assert!(cloudcode::picker_hidden_levels(&cfg).is_empty(), "three models fit");
}

#[test]
fn roles_flags_injection_and_unlock() {
    let cfg = catalog_cfg(false);
    let mut doc = json!({"flags": [{"name": "orchestrator-model-roles", "stringValue": "{\"orchestrators\":[\"n1\"],\"executors\":[\"e1\"]}"}]});
    cloudcode::inject_roles_into_experiments(doc.as_object_mut().unwrap(), &cfg);
    let roles: Value = serde_json::from_str(doc["flags"][0]["stringValue"].as_str().unwrap()).unwrap();
    assert_eq!(roles["executors"], json!(["e1", "liftgate/gpt-6.3-astra", "liftgate/claude-sonnet-api"]));

    let cfg = catalog_cfg(true);
    let mut doc = json!({});
    cloudcode::inject_roles_into_ai_code_config(doc.as_object_mut().unwrap(), &cfg);
    let roles: Value = serde_json::from_str(doc["experimentConfig"]["experimentFlags"][0]["stringValue"].as_str().unwrap()).unwrap();
    assert_eq!(roles["orchestrators"][0], "liftgate/gpt-6.3-astra");
    assert_eq!(roles["executors"][0], "liftgate/gpt-6.3-astra");
    assert!(roles["executors"].as_array().unwrap().contains(&json!("claude-sonnet-5-5")));

    let mut cat = json!({"models": {}});
    cloudcode::inject_models_into_catalog(cat.as_object_mut().unwrap(), &cfg);
    assert_eq!(cat["models"]["gemini-pro-orchestrator"]["recommended"], false);
}

#[test]
fn sanitize_cloud_code_body() {
    let synthetic = crate::protocol::encode_thought_signature("raw");
    let body = json!({"contents": [{"parts": [
        {"functionCall": {"name": "f"}, "thoughtSignature": synthetic},
        {"text": "t", "thoughtSignature": synthetic},
        {"text": "native", "thoughtSignature": "native-sig"},
    ]}]});
    let raw = serde_json::to_vec(&body).unwrap();
    let (out, stripped, modified) = cloudcode::sanitize_request_body(&raw, "");
    assert!(modified && !stripped);
    let v: Value = serde_json::from_slice(&out).unwrap();
    let parts = &v["contents"][0]["parts"];
    assert_eq!(parts[0]["thoughtSignature"], crate::protocol::PLACEHOLDER_THOUGHT_SIGNATURE);
    assert!(parts[1].get("thoughtSignature").is_none());
    assert_eq!(parts[2]["thoughtSignature"], "native-sig");

    // gzip input is decoded, sanitized and sent uncompressed.
    use std::io::Write;
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    gz.write_all(&raw).unwrap();
    let (out2, stripped, modified) = cloudcode::sanitize_request_body(&gz.finish().unwrap(), "gzip");
    assert!(stripped && modified);
    assert_eq!(out2, out);

    // Fast path: nothing to do, bytes untouched.
    let plain = br#"{"contents":[]}"#;
    assert_eq!(cloudcode::sanitize_request_body(plain, ""), (plain.to_vec(), false, false));
    assert!(!cloudcode::sanitize_request_body(b"not json thoughtSignature", "").2);
}

#[tokio::test]
async fn cloud_code_proxy_injects_and_falls_back() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    let app = axum::Router::new().fallback(any(move |req: Request| {
        let seen = s2.clone();
        async move {
            let path = req.uri().path().to_string();
            seen.lock().push(format!("{} {}", req.method(), req.uri()));
            match path.as_str() {
                "/v1internal:fetchAvailableModels" => json_resp(StatusCode::OK, json!({"models": {}})),
                "/v1internal:streamGenerateContent" => {
                    let b = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                    ([(header::CONTENT_TYPE, "text/event-stream")], format!("data: {}\n\n", String::from_utf8_lossy(&b))).into_response()
                }
                _ => (StatusCode::NOT_FOUND, "nope").into_response(),
            }
        }
    }));
    let up = spawn(app).await;
    let ts = start(vec![codex_provider("gpt-6.3-astra")], |_| {}, |_| {}).await;
    ts.state.cloud_code.set_overrides(&up, &up);
    let c = reqwest::Client::new();
    let v: Value = c.post(format!("{}/v1internal:fetchAvailableModels", ts.base)).header("authorization", "Bearer g").body("{}").send().await.unwrap().json().await.unwrap();
    assert!(v["models"].as_object().unwrap().keys().any(|k| k.starts_with("liftgate/gpt-6.3-astra")), "{v}");
    let synthetic = crate::protocol::encode_thought_signature("raw");
    let body = json!({"request": {"contents": [{"parts": [{"text": "x", "thoughtSignature": synthetic}]}]}});
    let txt = c.post(format!("{}/v1internal:streamGenerateContent?alt=sse", ts.base)).header("content-type", "application/json").json(&body).send().await.unwrap().text().await.unwrap();
    assert!(!txt.contains("thoughtSignature"), "{txt}");
    assert!(seen.lock().iter().any(|s| s.ends_with("streamGenerateContent?alt=sse")));
    assert_eq!(c.get(format!("{}/v1internal:unknown", ts.base)).send().await.unwrap().status(), 404);
}

// --- Breaker half-open probe (proxy_breaker_test.go) --------------------------

const PROBE_MODEL: &str = "probe-model";
const PROBE_BODY: &str = r#"{"contents":[{"role":"user","parts":[{"text":"ping"}]}]}"#;

/// Gateway with one provider whose breaker is open with an expired cooldown,
/// so the next routed request becomes the single half-open probe.
async fn breaker_probe_server(upstream: axum::Router) -> TestServer {
    let up = spawn(upstream).await;
    let mut p = anthropic_provider("probe-prov", &up, model(PROBE_MODEL, PROBE_MODEL, &["text"]));
    p.models[0].context_window = 100_000;
    p.models[0].max_tokens = 4096;
    let ts = start(
        vec![p],
        |c| {
            c.routing.fallback_enabled = false;
            c.guardrails.max_retries = 0;
        },
        |_| {},
    )
    .await;
    let limit = ts.state.store.get().guardrails.breaker_failure_limit;
    for _ in 0..limit {
        ts.state.guard.record_failure("probe-prov", "503 upstream");
    }
    assert_eq!(probe_health(&ts)["state"], "open");
    ts.state.guard.set_cooldown_elapsed_for_test("probe-prov");
    ts
}

fn probe_health(ts: &TestServer) -> Value {
    serde_json::to_value(ts.state.guard.snapshot(&["probe-prov".into()])).unwrap()[0].clone()
}

async fn wait_probe_released(ts: &TestServer) {
    for _ in 0..250 {
        if ts.state.guard.allow_provider("probe-prov") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("provider stuck excluded: half-open probe never released");
}

#[tokio::test]
async fn half_open_probe_released_after_4xx() {
    let up = axum::Router::new().route("/v1/messages", post(|| async { (StatusCode::BAD_REQUEST, r#"{"error":"invalid request"}"#) }));
    let ts = breaker_probe_server(up).await;
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/{PROBE_MODEL}:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap();
    assert_eq!(r.status(), 400);
    let h = probe_health(&ts);
    assert_eq!(h["state"], "half-open", "{h}");
    assert_eq!(h["consecutiveFailures"], ts.state.store.get().guardrails.breaker_failure_limit);
    assert!(ts.state.guard.allow_provider("probe-prov"), "probing flag never released");
    ts.state.guard.record_success("probe-prov");
    let plan = crate::router::resolve(&ts.state.store.get(), PROBE_MODEL, &Default::default(), Some(&ts.state.guard)).unwrap();
    assert_eq!(plan.primary.provider.id, "probe-prov");
    assert_eq!(probe_health(&ts)["state"], "closed");
}

#[tokio::test]
async fn half_open_probe_released_after_client_cancel() {
    let started = Arc::new(tokio::sync::Notify::new());
    let st = started.clone();
    let up = axum::Router::new().route(
        "/v1/messages",
        post(move || {
            let st = st.clone();
            async move {
                st.notify_one();
                std::future::pending::<()>().await;
                StatusCode::OK
            }
        }),
    );
    let ts = breaker_probe_server(up).await;
    let url = format!("{}/v1beta/models/{PROBE_MODEL}:generateContent", ts.base);
    let task = tokio::spawn(async move { reqwest::Client::new().post(url).body(PROBE_BODY).send().await });
    tokio::time::timeout(Duration::from_secs(5), started.notified()).await.expect("upstream never received the probe");
    task.abort();
    let _ = task.await;
    wait_probe_released(&ts).await;
    assert_eq!(probe_health(&ts)["consecutiveFailures"], ts.state.store.get().guardrails.breaker_failure_limit, "client cancel must not count as a failure");
}

#[tokio::test]
async fn half_open_probe_released_after_stream_client_cancel() {
    let up = axum::Router::new().route(
        "/v1/messages",
        post(|| async {
            let head = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":1}}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n";
            let s = futures_util::StreamExt::chain(futures_util::stream::once(async move { Ok::<_, std::io::Error>(bytes::Bytes::from(head)) }), futures_util::stream::pending());
            ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s))
        }),
    );
    let ts = breaker_probe_server(up).await;
    let mut r = reqwest::Client::new().post(format!("{}/v1beta/models/{PROBE_MODEL}:streamGenerateContent?alt=sse", ts.base)).body(PROBE_BODY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let first = tokio::time::timeout(Duration::from_secs(5), r.chunk()).await.unwrap().unwrap().unwrap();
    assert!(String::from_utf8_lossy(&first).contains("hi"));
    drop(r);
    wait_probe_released(&ts).await;
    assert_eq!(probe_health(&ts)["consecutiveFailures"], ts.state.store.get().guardrails.breaker_failure_limit);
}

// --- SIWC (siwc_proxy_test.go) -----------------------------------------------

/// OIDC discovery + refresh_token grants; counts refreshes.
async fn fake_siwc_issuer(refreshes: Arc<AtomicUsize>) -> String {
    use axum::routing::get;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let b = base.clone();
    let app = axum::Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || {
                let b = b.clone();
                async move { axum::Json(json!({"issuer": b, "authorization_endpoint": format!("{b}/authorize"), "token_endpoint": format!("{b}/oauth/token"), "jwks_uri": format!("{b}/jwks.json")})) }
            }),
        )
        .route(
            "/oauth/token",
            post(move |body: String| {
                let refreshes = refreshes.clone();
                async move {
                    if !body.contains("grant_type=refresh_token") {
                        return (StatusCode::BAD_REQUEST, r#"{"error":"unsupported_grant_type"}"#).into_response();
                    }
                    let n = refreshes.fetch_add(1, Ordering::SeqCst) + 1;
                    axum::Json(json!({"access_token": format!("at_fresh_{n}"), "refresh_token": format!("rt_rotated_{n}"), "token_type": "Bearer", "expires_in": 3600,
                        "scope": format!("openid profile email offline_access {}", crate::auth::SIWC_SHARING_SCOPE)}))
                    .into_response()
                }
            }),
        );
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    base
}

/// Gateway with one chatgpt-oauth (SIWC) provider pinned to a seeded account
/// whose cached token is locally valid.
async fn siwc_server(issuer: &str, resource_url: &str) -> TestServer {
    let (issuer, resource) = (issuer.to_string(), resource_url.to_string());
    let mut p = codex_provider("gpt-test");
    p.base_url = resource.clone();
    p.account_id = "chatgpt-test1".into();
    let ts = start(
        vec![p],
        |c| {
            c.routing.fallback_enabled = false;
            c.guardrails.max_retries = 0;
        },
        move |m| {
            m.issuer = issuer;
            m.resource_url = resource;
            m.codex_callback_addr = "127.0.0.1:0".into();
            // Never launch a real browser from tests; the flow then waits.
            m.browser_opener = Some(Arc::new(|_: &str| Ok(())));
        },
    )
    .await;
    ts.state
        .siwc
        .mutate_accounts(|a| {
            *a = vec![Account {
                id: "chatgpt-test1".into(),
                subject: "user-123".into(),
                client_id: "client_abc".into(),
                status: "connected".into(),
                active: true,
                sharing_enabled: true,
                access_token: "at_cached".into(),
                refresh_token: "rt_initial".into(),
                expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
                ..Default::default()
            }];
            Ok(())
        })
        .unwrap();
    ts
}

fn responses_json(text: &str) -> Value {
    json!({"id": "resp_1", "model": "gpt-test", "status": "completed",
        "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}],
        "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}})
}

#[tokio::test]
async fn siwc_refresh_on_401_then_retry() {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let issuer = fake_siwc_issuer(refreshes.clone()).await;
    let cap = Arc::new(Capture::default());
    let c2 = cap.clone();
    let up = spawn(axum::Router::new().route(
        "/v1/responses",
        post(move |headers: HeaderMap| {
            let cap = c2.clone();
            async move {
                let tok = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").trim_start_matches("Bearer ").to_string();
                cap.auths.lock().push(tok.clone());
                if tok == "at_cached" {
                    return (StatusCode::UNAUTHORIZED, r#"{"error":{"code":"token_expired"}}"#).into_response();
                }
                axum::Json(responses_json("pong")).into_response()
            }
        }),
    ))
    .await;
    let ts = siwc_server(&issuer, &format!("{up}/v1")).await;
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/gpt-test:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains("pong"));
    assert_eq!(*cap.auths.lock(), vec!["at_cached".to_string(), "at_fresh_1".to_string()]);
    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn siwc_persistent_401_retries_only_once() {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let issuer = fake_siwc_issuer(refreshes.clone()).await;
    let cap = Arc::new(Capture::default());
    let c2 = cap.clone();
    let up = spawn(axum::Router::new().route(
        "/v1/responses",
        post(move || {
            let cap = c2.clone();
            async move {
                cap.hits.fetch_add(1, Ordering::SeqCst);
                (StatusCode::UNAUTHORIZED, r#"{"error":{"code":"invalid_token"}}"#)
            }
        }),
    ))
    .await;
    let ts = siwc_server(&issuer, &format!("{up}/v1")).await;
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/gpt-test:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(cap.hits.load(Ordering::SeqCst), 2, "initial call + exactly one auth retry");
    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn chatgpt_sign_in_api_is_async() {
    let issuer = fake_siwc_issuer(Arc::new(AtomicUsize::new(0))).await;
    let ts = siwc_server(&issuer, "https://api.openai.com/v1").await;
    let c = reqwest::Client::new();
    let status = || async { c.get(format!("{}/api/v1/chatgpt/signin/status", ts.base)).send().await.unwrap().json::<Value>().await.unwrap() };
    let st = status().await;
    assert_eq!(st["ok"], true);
    assert_eq!(st["status"]["status"], "idle", "{st}");

    let t0 = Instant::now();
    let r = c.post(format!("{}/api/v1/chatgpt/signin", ts.base)).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), 202);
    assert!(t0.elapsed() < Duration::from_secs(10), "signin POST must return immediately");

    let mut last = String::new();
    for _ in 0..500 {
        last = status().await["status"]["status"].as_str().unwrap_or("").to_string();
        if matches!(last.as_str(), "pending" | "error" | "success") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(last, "pending", "{}", status().await);
    assert_eq!(c.post(format!("{}/api/v1/chatgpt/signin", ts.base)).json(&json!({})).send().await.unwrap().status(), 409);
    assert_eq!(c.post(format!("{}/api/v1/chatgpt/cancel", ts.base)).json(&json!({})).send().await.unwrap().status(), 200);
    for _ in 0..250 {
        if status().await["status"]["status"] == "cancelled" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let raw = c.get(format!("{}/api/v1/chatgpt/signin/status", ts.base)).send().await.unwrap().text().await.unwrap();
    assert!(raw.contains("\"cancelled\""), "{raw}");
    for secret in ["rt_initial", "at_cached", "refreshToken", "accessToken"] {
        assert!(!raw.contains(secret), "signin status leaks {secret}: {raw}");
    }
}

// --- Codex extras (codex_proxy_test.go) ----------------------------------------

#[tokio::test]
async fn codex_refresh_on_401() {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let issuer = fake_siwc_issuer(refreshes.clone()).await;
    let cap = Arc::new(Capture::default());
    let c2 = cap.clone();
    let backend = spawn(axum::Router::new().route(
        "/responses",
        post(move |headers: HeaderMap| {
            let cap = c2.clone();
            async move {
                let tok = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").trim_start_matches("Bearer ").to_string();
                cap.auths.lock().push(tok.clone());
                if tok == "at_cached" {
                    return (StatusCode::UNAUTHORIZED, r#"{"error":"token_expired"}"#).into_response();
                }
                ([(header::CONTENT_TYPE, "text/event-stream")], codex_sse("pong")).into_response()
            }
        }),
    ))
    .await;
    let ts = codex_server_with_issuer(&backend, vec![codex_account("a1", "at_cached", 1)], &issuer).await;
    let r = reqwest::Client::new().post(format!("{}/v1beta/models/gpt-6.3-astra:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains("pong"));
    assert_eq!(*cap.auths.lock(), vec!["at_cached".to_string(), "at_fresh_1".to_string()]);
    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn chatgpt_models_api_uses_codex_backend() {
    let seen = Arc::new(Mutex::new(Vec::<HeaderMap>::new()));
    let s2 = seen.clone();
    let backend = spawn(axum::Router::new().route(
        "/models",
        axum::routing::get(move |headers: HeaderMap, q: axum::extract::Query<std::collections::HashMap<String, String>>| {
            let seen = s2.clone();
            async move {
                seen.lock().push(headers);
                if q.get("client_version").is_none_or(|v| v.is_empty()) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                r#"{"models":[{"slug":"gpt-6.3-astra","display_name":"GPT-6.3 Astra","context_window":272000,"default_reasoning_level":"low","supported_reasoning_efforts":["low","medium","high","xhigh","ultra"],"input_modalities":["text","image"]}]}"#.into_response()
            }
        }),
    ))
    .await;
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 1)]).await;
    let out: Value = reqwest::Client::new().post(format!("{}/api/v1/chatgpt/models", ts.base)).json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["authMode"], "codex");
    assert_eq!(out["baseUrl"], crate::auth::DEFAULT_CODEX_BASE_URL);
    let models = out["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"], "gpt-6.3-astra");
    assert_eq!(models[0]["contextWindow"], 272000);
    assert_eq!(models[0]["defaultEffort"], "low");
    assert!(models[0]["reasoningEfforts"].as_array().unwrap().contains(&json!("ultra")));
    let h = seen.lock()[0].clone();
    assert_eq!(h["originator"], crate::auth::CODEX_ORIGINATOR);
    assert_eq!(h["chatgpt-account-id"], "acct_a1");
}

#[tokio::test]
async fn chatgpt_import_codex_ignores_body_path() {
    use base64::Engine as _;
    let ts = codex_server("http://127.0.0.1:9", vec![]).await;
    let b64 = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
    let jwt = |sub: &str| format!("{}.{}.sig", b64(r#"{"alg":"RS256"}"#), b64(&json!({"sub": sub, "exp": 9_999_999_999i64}).to_string()));
    // A valid-looking file at a smuggled path must be ignored...
    let other = ts._dir.path().join("smuggle").join("auth.json");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, json!({"access_token": jwt("smuggled"), "refresh_token": "rt_smuggle"}).to_string()).unwrap();
    let c = reqwest::Client::new();
    let url = format!("{}/api/v1/chatgpt/import-codex", ts.base);
    let body = json!({"path": other, "file": other});
    let r = c.post(&url).json(&body).send().await.unwrap();
    assert_eq!(r.status(), 400, "no sandboxed ~/.codex login yet");
    assert!(ts.state.siwc.list().unwrap().is_empty());
    // ...while the fixed ~/.codex/auth.json (sandboxed home) is imported.
    let fixed = ts._dir.path().join("home").join(".codex").join("auth.json");
    std::fs::create_dir_all(fixed.parent().unwrap()).unwrap();
    std::fs::write(&fixed, json!({"tokens": {"access_token": jwt("real-user"), "refresh_token": "rt_real"}}).to_string()).unwrap();
    let out: Value = c.post(&url).json(&body).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], true, "{out}");
    let raw = out.to_string();
    assert!(!raw.contains("smuggled") && !raw.contains("rt_real") && !raw.contains("refreshToken"), "{raw}");
    assert_eq!(ts.state.siwc.list().unwrap().len(), 1);
}

#[tokio::test]
async fn provider_test_codex_sse_failure_surfaces() {
    let backend = spawn(axum::Router::new().route(
        "/responses",
        post(|| async {
            ([(header::CONTENT_TYPE, "text/event-stream")], "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"server_error\",\"message\":\"codex exploded\"}}}\n\n")
        }),
    ))
    .await;
    let ts = codex_server(&backend, vec![codex_account("a1", "tok-a1", 1)]).await;
    let out: Value =
        reqwest::Client::new().post(format!("{}/api/v1/providers/test", ts.base)).json(&json!({"providerId":"chatgpt-sub","modelId":"gpt-6.3-astra"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], false, "{out}");
    assert!(out["error"].as_str().unwrap_or("").contains("codex exploded"), "{out}");
}

// --- server_test.go ----------------------------------------------------------

#[tokio::test]
async fn admin_hardening_and_telemetry_redaction() {
    let echo = spawn(
        axum::Router::new()
            .route("/redirect-meta/v1/messages", post(|| async { (StatusCode::FOUND, [(header::LOCATION, "https://169.254.169.254/latest/meta-data")]) }))
            .route("/v1/messages", post(|| async { (StatusCode::BAD_REQUEST, "invalid request echoing SECRET_PROMPT_CANARY_XYZ") })),
    )
    .await;
    let mut p = anthropic_provider("mm", &echo, model("MiniMax-M3.1-Flash", "minimax-m3.1-flash", &["text"]));
    p.api_key = SecretString::new("sk-mm-secret-9999");
    p.custom_headers.insert("X-Gateway-Token".into(), "tok-super-secret-header-123".into());
    let ts = start(vec![p], |_| {}, |_| {}).await;
    let c = reqwest::Client::new();

    for path in ["/api/v1/metrics/reset", "/api/v1/breaker/reset", "/api/v1/antigravity/sync"] {
        assert_eq!(c.get(format!("{}{path}", ts.base)).send().await.unwrap().status(), 405, "GET {path}");
    }
    let r = c.put(format!("{}/api/v1/config", ts.base)).header("content-type", "text/plain").body("{}").send().await.unwrap();
    assert_eq!(r.status(), 415);
    let cfg_body = c.get(format!("{}/api/v1/config", ts.base)).send().await.unwrap().text().await.unwrap();
    assert!(!cfg_body.contains("tok-super-secret-header-123") && !cfg_body.contains("sk-mm-secret-9999"), "{cfg_body}");

    // An upstream 400 echoing the prompt never reaches persisted telemetry.
    let r =
        c.post(format!("{}/v1beta/models/minimax-m3.1-flash:generateContent", ts.base)).body(r#"{"contents":[{"role":"user","parts":[{"text":"SECRET_PROMPT_CANARY_XYZ"}]}]}"#).send().await.unwrap();
    assert_eq!(r.status(), 400);
    let sum = ts.wait_requests(1).await;
    assert_eq!(sum.recent_requests.len(), 1);
    assert!(!sum.recent_requests[0].error.contains("SECRET_PROMPT_CANARY_XYZ"), "{:?}", sum.recent_requests[0].error);

    // Outbound redirects to metadata hosts are blocked.
    let mut cfg = ts.state.store.get();
    cfg.providers[0].base_url = format!("{echo}/redirect-meta");
    ts.state.store.save(cfg).unwrap();
    let body = c.post(format!("{}/v1beta/models/minimax-m3.1-flash:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap().text().await.unwrap();
    assert!(body.contains("blocked unsafe redirect") || body.contains("blocked cross-host redirect"), "{body}");
    assert!(!body.contains("sk-mm-secret-9999") && !body.contains("tok-super-secret-header-123"), "{body}");
}

#[tokio::test]
async fn discover_models_draft_probe_and_sync_save() {
    let mock = spawn(axum::Router::new().fallback(|uri: http::Uri, headers: HeaderMap| async move {
        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer sk-draft-123456") {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        match uri.path() {
            "/v1/models" => axum::Json(json!({"data":[{"id":"gpt-4.1","name":"GPT 4.1"},{"id":"o4-mini"}]})).into_response(),
            "/v1/chat/completions" => {
                axum::Json(json!({"id":"chatcmpl-1","choices":[{"message":{"role":"assistant","content":"OK"}}],"usage":{"prompt_tokens":5,"completion_tokens":2}})).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }))
    .await;
    let ts = start(vec![], |_| {}, |_| {}).await;
    let c = reqwest::Client::new();
    let draft = json!({"providerId":"openai-1","baseUrl":format!("{mock}/v1"),"api":"openai-compatible","auth":"bearer","apiKey":"sk-draft-123456"});

    let out: Value = c.post(format!("{}/api/v1/providers/models", ts.base)).json(&draft).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["models"].as_array().unwrap().len(), 2);
    assert_eq!(out["models"][0]["id"], "gpt-4.1");

    let r = c.post(format!("{}/api/v1/providers/models", ts.base)).json(&json!({"baseUrl":"http://169.254.169.254/latest","api":"openai-compatible","auth":"none"})).send().await.unwrap();
    assert_eq!(r.status(), 400);

    let mut probe = draft.clone();
    probe["modelId"] = json!("gpt-4.1");
    let out: Value = c.post(format!("{}/api/v1/providers/test", ts.base)).json(&probe).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], true, "{out}");

    // PUT ?sync=1 saves the vault and applies the Antigravity sync.
    let mut cfg = serde_json::to_value(crate::config::Config::default()).unwrap();
    cfg["providers"] = json!([{"id":"openai-1","name":"OpenAI 1","enabled":true,"api":"openai-compatible","baseUrl":format!("{mock}/v1"),"authType":"bearer","apiKey":"sk-draft-123456",
        "models":[{"id":"gpt-4.1","alias":"gpt-4.1","name":"GPT 4.1","enabled":true,"inputs":["text"],"contextWindow":128000,"maxTokens":16384,"supportsTools":true}]}]);
    let out: Value = c.put(format!("{}/api/v1/config?sync=1", ts.base)).json(&cfg).send().await.unwrap().json().await.unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["synced"], true, "{out}");
    assert_eq!(out["settingsChanged"], true, "{out}");
    let saved = ts.state.store.get();
    assert_eq!(saved.providers[0].api_key.expose(), "sk-draft-123456");
}

// --- Pool (codex_pool_test.go) -------------------------------------------------

fn pool_accounts() -> Vec<Account> {
    let mut p2 = codex_account("p2", "at_p2", 2);
    p2.active = false;
    let mut p1 = codex_account("p1", "at_p1", 1);
    p1.active = true;
    vec![p1, p2]
}

async fn generate(ts: &TestServer) -> reqwest::Response {
    reqwest::Client::new().post(format!("{}/v1beta/models/gpt-6.3-astra:generateContent", ts.base)).body(PROBE_BODY).send().await.unwrap()
}

#[tokio::test]
async fn pool_401_fails_over_after_one_refresh() {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let issuer = fake_siwc_issuer(refreshes.clone()).await;
    let cap = Arc::new(Capture::default());
    let c2 = cap.clone();
    let backend = spawn(axum::Router::new().route(
        "/responses",
        post(move |headers: HeaderMap| {
            let cap = c2.clone();
            async move {
                let tok = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").trim_start_matches("Bearer ").to_string();
                cap.auths.lock().push(tok.clone());
                if tok == "at_p1" || tok == "at_fresh_1" {
                    return (StatusCode::UNAUTHORIZED, r#"{"error":{"code":"invalid_token"}}"#).into_response();
                }
                ([(header::CONTENT_TYPE, "text/event-stream")], codex_sse("pong-after-401")).into_response()
            }
        }),
    ))
    .await;
    let ts = codex_server_with_issuer(&backend, pool_accounts(), &issuer).await;
    let r = generate(&ts).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-liftgate-account"], "p2");
    // p1 initial + p1 refreshed retry + p2.
    assert_eq!(*cap.auths.lock(), vec!["at_p1".to_string(), "at_fresh_1".to_string(), "at_p2".to_string()]);
}

#[tokio::test]
async fn pool_round_robin_spreads_requests() {
    let backend = codex_backend(Arc::new(Capture::default()), &[]).await;
    let ts = codex_server(&backend, pool_accounts()).await;
    ts.state.siwc.set_pool_config(crate::auth::PoolConfig { strategy: "round-robin".into(), sticky_limit: 1, ..Default::default() }).unwrap();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for _ in 0..4 {
        let r = generate(&ts).await;
        assert_eq!(r.status(), 200);
        *seen.entry(r.headers()["x-liftgate-account"].to_str().unwrap().to_string()).or_default() += 1;
    }
    assert_eq!((seen["p1"], seen["p2"]), (2, 2), "{seen:?}");
}

#[tokio::test]
async fn pool_400_no_failover_no_cooldown() {
    let cap = Arc::new(Capture::default());
    let c2 = cap.clone();
    let backend = spawn(axum::Router::new().route(
        "/responses",
        post(move || {
            let cap = c2.clone();
            async move {
                cap.hits.fetch_add(1, Ordering::SeqCst);
                (StatusCode::BAD_REQUEST, r#"{"error":{"message":"invalid request payload"}}"#)
            }
        }),
    ))
    .await;
    let ts = codex_server(&backend, pool_accounts()).await;
    for i in 0..2 {
        let r = generate(&ts).await;
        assert_eq!(r.status(), 400, "request #{i}");
    }
    assert_eq!(cap.hits.load(Ordering::SeqCst), 2, "one call per request, no failover");
    let sum = ts.wait_requests(2).await;
    assert!(sum.recent_requests.iter().all(|e| e.account_id == "p1"), "must stay on p1: {:?}", sum.recent_requests.iter().map(|e| &e.account_id).collect::<Vec<_>>());
}

#[tokio::test]
async fn pool_admin_endpoints() {
    let ts = codex_server("http://127.0.0.1:9", pool_accounts()).await;
    let c = reqwest::Client::new();
    let post_json = |path: &'static str, body: Value| {
        let c = c.clone();
        let url = format!("{}{path}", ts.base);
        async move {
            let r = c.post(url).json(&body).send().await.unwrap();
            let code = r.status().as_u16();
            (code, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let acc: Value = c.get(format!("{}/api/v1/chatgpt/accounts", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(acc["ok"], true);
    assert_eq!(acc["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(acc["pool"]["strategy"], "fill-first");
    assert_eq!(acc["pool"]["stickyLimit"], crate::auth::DEFAULT_STICKY_LIMIT);

    let (code, out) = post_json("/api/v1/chatgpt/pool", json!({"strategy":"round-robin","stickyLimit":5})).await;
    assert_eq!((code, &out["pool"]["strategy"], &out["pool"]["stickyLimit"]), (200, &json!("round-robin"), &json!(5)), "{out}");

    let (code, out) = post_json("/api/v1/chatgpt/toggle", json!({"accountId":"p1","enabled":false})).await;
    assert_eq!(code, 200, "{out}");
    for a in out["accounts"].as_array().unwrap() {
        if a["id"] == "p1" {
            assert_eq!(a["disabled"], true, "{a}");
        }
        if a["id"] == "p2" {
            assert_eq!(a["active"], true, "p2 must be promoted: {a}");
        }
    }

    let (code, out) = post_json("/api/v1/chatgpt/reorder", json!({"order":["p2","p1"]})).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(out["accounts"][0]["id"], "p2");

    ts.state.siwc.mark_account_failed("p2", "gpt-6.3-astra", 429, &[], "");
    let (code, out) = post_json("/api/v1/chatgpt/reset-cooldown", json!({"accountId":"p2"})).await;
    assert_eq!(code, 200, "{out}");
    let now = chrono::Utc::now().timestamp_millis();
    for a in out["accounts"].as_array().unwrap() {
        assert!(a["cooldownUntil"].as_i64().unwrap_or(0) <= now, "cooldown not cleared: {a}");
    }

    assert_eq!(post_json("/api/v1/chatgpt/toggle", json!({})).await.0, 400);
    assert_eq!(post_json("/api/v1/chatgpt/reorder", json!({"order":["nope"]})).await.0, 400);
}

#[tokio::test]
async fn shutdown_endpoint_stops_serve_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(Some(dir.path().join("config.json"))).unwrap();
    let tel = telemetry::Store::new(Some(dir.path().join("data")));
    let state = AppState::new(store, tel, sandbox_env(&dir));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let task = tokio::spawn(serve_on(l, state, std::future::pending()));
    let c = reqwest::Client::new();
    // A cross-site page must not be able to stop the gateway.
    let r = c.post(format!("{base}/api/v1/shutdown")).header("sec-fetch-site", "cross-site").json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = c.get(format!("{base}/api/v1/shutdown")).send().await.unwrap();
    assert_eq!(r.status(), 405);
    let r = c.post(format!("{base}/api/v1/shutdown")).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    tokio::time::timeout(Duration::from_secs(5), task).await.expect("server stops").unwrap().unwrap();
}

/// Wake-up: only an idle 5-hour window gets a request; running windows and
/// weekly-limited accounts are left alone and not re-checked before reset.
#[tokio::test]
async fn wake_up_starts_only_idle_windows() {
    let cap = Arc::new(Capture::default());
    let usage_hits = Arc::new(AtomicUsize::new(0));
    let future = (chrono::Utc::now() + chrono::Duration::hours(3)).timestamp();
    let backend = {
        let cap = cap.clone();
        let usage_hits = usage_hits.clone();
        let app = axum::Router::new()
            .route(
                "/responses",
                post(move |headers: HeaderMap, body: bytes::Bytes| {
                    let cap = cap.clone();
                    async move {
                        cap.hits.fetch_add(1, Ordering::SeqCst);
                        cap.auths.lock().push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
                        cap.payloads.lock().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                        ([(header::CONTENT_TYPE, "text/event-stream")], codex_sse("OK")).into_response()
                    }
                }),
            )
            .route(
                "/usage",
                axum::routing::get(move |headers: HeaderMap| {
                    let usage_hits = usage_hits.clone();
                    async move {
                        usage_hits.fetch_add(1, Ordering::SeqCst);
                        let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                        let (session, weekly, reached) = match auth {
                            "Bearer tok-idle" => (0, 10, false),
                            "Bearer tok-busy" => (40, 10, false),
                            _ => (0, 100, true),
                        };
                        // An idle window's reset moves with each lookup: now + 5h.
                        let reset = if session == 0 && !reached { chrono::Utc::now().timestamp() + 18000 } else { future };
                        axum::Json(json!({"rate_limit": {"limit_reached": reached,
                            "primary_window": {"used_percent": session, "limit_window_seconds": 18000, "reset_at": reset},
                            "secondary_window": {"used_percent": weekly, "reset_at": future}}}))
                    }
                }),
            );
        spawn(app).await
    };
    let (b, u) = (backend.clone(), format!("{backend}/usage"));
    let ts = start(
        vec![codex_provider("gpt-6.3-astra")],
        |_| {},
        move |m| {
            m.codex_base_url = b;
            m.codex_usage_url = u;
            m.issuer = "http://127.0.0.1:9".into();
        },
    )
    .await;
    ts.state
        .siwc
        .mutate_accounts(|a| {
            *a = vec![codex_account("idle", "tok-idle", 1), codex_account("busy", "tok-busy", 2), codex_account("weekly", "tok-weekly", 3)];
            Ok(())
        })
        .unwrap();
    let c = reqwest::Client::new();

    // Partial pool updates keep the fields they omit.
    let r: Value = c.post(format!("{}/api/v1/chatgpt/pool", ts.base)).json(&json!({"wakeUp": true})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["pool"]["wakeUp"], true, "{r}");
    let r: Value = c.post(format!("{}/api/v1/chatgpt/pool", ts.base)).json(&json!({"strategy": "round-robin"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["pool"]["wakeUp"], true, "{r}");
    assert_eq!(r["pool"]["strategy"], "round-robin");

    let r: Value = c.post(format!("{}/api/v1/chatgpt/wake", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["results"], json!([{"accountId": "idle", "ok": true}]), "{r}");
    assert_eq!(cap.hits.load(Ordering::SeqCst), 1);
    assert_eq!(cap.auths.lock()[0], "Bearer tok-idle");
    let p = cap.payloads.lock()[0].clone();
    assert_eq!((p["model"].as_str(), p["stream"].as_bool(), p["store"].as_bool()), (Some("gpt-6.3-astra"), Some(true), Some(false)), "{p}");
    assert_eq!(p["reasoning"]["effort"], "low");
    let idle = r["accounts"].as_array().unwrap().iter().find(|a| a["id"] == "idle").unwrap().clone();
    assert!(idle["lastWakeAt"].as_i64().unwrap_or(0) > 0, "{idle}");
    assert_eq!(usage_hits.load(Ordering::SeqCst), 3);

    // Nothing is due until a window resets: no quota lookups, no requests.
    let r: Value = c.post(format!("{}/api/v1/chatgpt/wake", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["results"], json!([]), "{r}");
    assert_eq!(cap.hits.load(Ordering::SeqCst), 1);
    assert_eq!(usage_hits.load(Ordering::SeqCst), 3);

    // Without an enabled ChatGPT model there is nothing to send.
    let mut cfg = ts.state.store.get();
    cfg.providers.iter_mut().for_each(|p| p.enabled = false);
    assert_eq!(super::wake::wake_model(&cfg, ""), crate::auth::WakeModel::default());
}

#[test]
fn wake_model_prefers_the_smallest() {
    let mut p = codex_provider("gpt-6.3-astra");
    let base = p.models[0].clone();
    let m = |id: &str, enabled: bool| ModelConfig { id: id.into(), enabled, ..base.clone() };
    p.models = vec![m("gpt-6.3-astra", true), m("gpt-6-sol", true), m("gpt-7-spark-mini", true), m("gpt-6-luna", true), m("gpt-5.6-luna", false)];
    let mut cfg = crate::config::Config { providers: vec![p], ..Default::default() };
    let pick = |cfg: &crate::config::Config, pref: &str| super::wake::wake_model(cfg, pref);
    // Spark has its own limit; luna is the smallest tier; enabled beats disabled.
    assert_eq!(pick(&cfg, ""), crate::auth::WakeModel { id: "gpt-6-luna".into(), effort: "low".into() });
    cfg.providers[0].models[3].enabled = false;
    assert_eq!(pick(&cfg, "").id, "gpt-6-luna", "catalog order breaks the tie");
    // A chosen model wins; an unknown choice falls back to auto.
    assert_eq!(pick(&cfg, "gpt-6-sol").id, "gpt-6-sol");
    assert_eq!(pick(&cfg, "gone-model").id, "gpt-6-luna");
}

#[tokio::test]
async fn plugin_uninstall_endpoint() {
    let ts = start(vec![], |_| {}, |_| {}).await;
    let plug = ts.state.env.home.join(".gemini/config/plugins/liftgate");
    std::fs::create_dir_all(&plug).unwrap();
    let c = reqwest::Client::new();
    assert_eq!(c.get(format!("{}/api/v1/plugin/uninstall", ts.base)).send().await.unwrap().status(), 405);
    let r: Value = c.post(format!("{}/api/v1/plugin/uninstall", ts.base)).json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["removal"]["removed"], json!(["liftgate"]), "{r}");
    assert_eq!(r["removal"]["pending"], false);
    assert!(!plug.exists());
    let ov: Value = c.get(format!("{}/api/v1/overview", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(ov["pluginRemovalPending"], false);
    let r: Value = c.post(format!("{}/api/v1/plugin/uninstall", ts.base)).json(&json!({"cancel": true})).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["cancelled"], false);
}

#[tokio::test]
async fn wake_and_plugin_routes_accept_an_empty_body() {
    let ts = start(vec![], |_| {}, |_| {}).await;
    let c = reqwest::Client::new();
    // No accounts: nothing to wake, and no model is needed.
    let r: Value = c.post(format!("{}/api/v1/chatgpt/wake", ts.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["results"], json!([]), "{r}");
    let r = c.post(format!("{}/api/v1/plugin/uninstall", ts.base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    // A malformed cancel is rejected, never taken as a removal.
    let r = c.post(format!("{}/api/v1/plugin/uninstall", ts.base)).body(r#"{"cancel":"yes"}"#).send().await.unwrap();
    assert_eq!(r.status(), 400);
    // Cross-site browser requests are refused like every admin route.
    let r = c.post(format!("{}/api/v1/plugin/uninstall", ts.base)).header("sec-fetch-site", "cross-site").send().await.unwrap();
    assert_eq!(r.status(), 403);
}

/// Load test (not part of `cargo test`): gateway overhead on top of a local
/// upstream, unary and streaming, with a long conversation to translate.
/// Run: cargo test --release perf_gateway_overhead -- --ignored --nocapture
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore]
async fn perf_gateway_overhead() {
    let mock = spawn(anthropic_mock()).await;
    let ts = start(
        vec![anthropic_provider("anth", &mock, model("claude-perf", "claude-perf", &["text"]))],
        |c| {
            c.guardrails.max_requests_per_minute = 1_000_000;
            c.guardrails.max_concurrent = 1_000;
        },
        |_| {},
    )
    .await;
    // ~60 turns, ~120 KB: a realistic agent history to translate per request.
    let turns: Vec<Value> =
        (0..60).map(|i| json!({"role": if i % 2 == 0 { "user" } else { "model" }, "parts": [{"text": format!("turn {i}: {}", "lorem ipsum dolor sit amet ".repeat(75))}]})).collect();
    let big = json!({"contents": turns, "systemInstruction": {"parts": [{"text": "You are a coding agent. ".repeat(200)}]}}).to_string();
    let c = reqwest::Client::builder().pool_max_idle_per_host(256).build().unwrap();

    async fn run(c: &reqwest::Client, url: String, body: String, n: usize, conc: usize, direct: bool) -> (Vec<f64>, f64, usize) {
        let sem = Arc::new(tokio::sync::Semaphore::new(conc));
        let t0 = std::time::Instant::now();
        let mut tasks = vec![];
        for _ in 0..n {
            let (c, url, body, sem) = (c.clone(), url.clone(), body.clone(), sem.clone());
            tasks.push(tokio::spawn(one_request(c, url, body, sem, direct)));
        }
        let mut lat = vec![];
        let mut errors = 0;
        for t in tasks {
            match t.await.unwrap() {
                Some(ms) => lat.push(ms),
                None => errors += 1,
            }
        }
        lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (lat, t0.elapsed().as_secs_f64(), errors)
    }
    async fn one_request(c: reqwest::Client, url: String, body: String, sem: Arc<tokio::sync::Semaphore>, direct: bool) -> Option<f64> {
        let _p = sem.acquire().await.unwrap();
        let t = std::time::Instant::now();
        let mut rb = c.post(&url).body(body);
        if direct {
            rb = rb.header("x-api-key", "sk-secret-unit-test");
        }
        let r = rb.send().await.ok()?;
        let ok = r.status().is_success();
        let _ = r.bytes().await.ok()?;
        ok.then(|| t.elapsed().as_secs_f64() * 1000.0)
    }
    let pct = |v: &[f64], p: f64| if v.is_empty() { f64::NAN } else { v[((v.len() as f64 - 1.0) * p).round() as usize] };
    let report = |name: &str, (lat, secs, errors): (Vec<f64>, f64, usize)| {
        println!(
            "{name:<34} n={:<5} err={errors:<3} {:>7.0} req/s  p50 {:>6.2} ms  p95 {:>6.2} ms  p99 {:>6.2} ms",
            lat.len() + errors,
            (lat.len() + errors) as f64 / secs,
            pct(&lat, 0.5),
            pct(&lat, 0.95),
            pct(&lat, 0.99)
        );
        errors
    };
    let anth_body = json!({"model": "claude-perf", "max_tokens": 64, "messages": [{"role": "user", "content": "ping"}]}).to_string();
    let small = PROBE_BODY.to_string();
    let unary = format!("{}/v1beta/models/claude-perf:generateContent", ts.base);
    let stream = format!("{}/v1beta/models/claude-perf:streamGenerateContent?alt=sse", ts.base);
    // Warm up connections and caches.
    let _ = run(&c, unary.clone(), small.clone(), 200, 16, false).await;

    let mut errors = 0;
    errors += report("upstream direct (baseline)", run(&c, format!("{mock}/v1/messages"), anth_body, 2000, 32, true).await);
    errors += report("gateway unary, small", run(&c, unary.clone(), small.clone(), 2000, 32, false).await);
    errors += report("gateway stream, small", run(&c, stream.clone(), small.clone(), 2000, 32, false).await);
    errors += report("gateway unary, 120 KB history", run(&c, unary.clone(), big.clone(), 1000, 32, false).await);
    errors += report("gateway stream, 120 KB history", run(&c, stream.clone(), big.clone(), 1000, 32, false).await);
    errors += report("gateway unary, small, 1 at a time", run(&c, unary.clone(), small.clone(), 500, 1, false).await);
    errors += report("gateway unary, small, 128 at once", run(&c, unary, small, 4000, 128, false).await);
    let h = format!("{}/healthz", ts.base);
    let t = std::time::Instant::now();
    for _ in 0..1000 {
        c.get(&h).send().await.unwrap().bytes().await.unwrap();
    }
    println!("{:<34} {:>7.3} ms per request", "healthz (sequential)", t.elapsed().as_secs_f64());
    let o = format!("{}/api/v1/overview", ts.base);
    let t = std::time::Instant::now();
    for _ in 0..200 {
        c.get(&o).send().await.unwrap().bytes().await.unwrap();
    }
    println!("{:<34} {:>7.3} ms per request (after ~14k requests)", "overview (sequential)", t.elapsed().as_secs_f64() * 5.0);
    assert_eq!(errors, 0, "every request must succeed under load");
}

/// UI sandbox (not part of `cargo test`): a gateway with fake providers and
/// ChatGPT accounts on mocks and a sandboxed HOME, for driving Liftgate
/// Studio in a browser without touching the real machine. Prints its URL
/// and serves for LIFTGATE_UI_SANDBOX_SECS (default 900).
/// Run: cargo test --release ui_sandbox_gateway -- --ignored --nocapture
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn ui_sandbox_gateway() {
    let anth = spawn(anthropic_mock()).await;
    let future = (chrono::Utc::now() + chrono::Duration::hours(2)).timestamp();
    let codex = spawn(
        axum::Router::new()
            .route("/responses", post(|| async { ([(header::CONTENT_TYPE, "text/event-stream")], codex_sse("OK")).into_response() }))
            .route(
                "/usage",
                axum::routing::get(move |headers: HeaderMap| async move {
                    let idle = headers.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer tok-b");
                    let (used, reset) = if idle { (0, chrono::Utc::now().timestamp() + 18000) } else { (42, future) };
                    axum::Json(json!({"plan_type": "plus", "rate_limit": {"primary_window": {"used_percent": used, "limit_window_seconds": 18000, "reset_at": reset}, "secondary_window": {"used_percent": 12, "reset_at": future + 86400}}}))
                }),
            ),
    )
    .await;
    let (cb, cu) = (codex.clone(), format!("{codex}/usage"));
    let mut sub = codex_provider("gpt-6.3-astra");
    let base_model = sub.models[0].clone();
    sub.models.push(ModelConfig { id: "gpt-6-luna".into(), alias: "gpt-6-luna".into(), name: "gpt-6-luna".into(), enabled: false, ..base_model });
    let ts = start(
        vec![anthropic_provider("anth", &anth, model("claude-ui", "claude-ui", &["text", "image"])), sub],
        |c| c.guardrails.max_requests_per_minute = 10_000,
        move |m| {
            m.codex_base_url = cb;
            m.codex_usage_url = cu;
            m.issuer = "http://127.0.0.1:9".into();
        },
    )
    .await;
    let mut a = codex_account("acct-a", "tok-a", 1);
    a.email = "plus-a@example.test".into();
    a.plan_type = "plus".into();
    let mut b = codex_account("acct-b", "tok-b", 2);
    b.email = "team-b@example.test".into();
    b.plan_type = "team".into();
    ts.state
        .siwc
        .mutate_accounts(|accs| {
            *accs = vec![a, b];
            Ok(())
        })
        .unwrap();
    std::fs::create_dir_all(ts.state.env.home.join(".gemini/config/plugins/liftgate")).unwrap();
    // Some traffic for the Usage and Activity views.
    let c = reqwest::Client::new();
    for m in ["claude-ui", "gpt-6.3-astra", "claude-ui"] {
        let _ = c.post(format!("{}/v1beta/models/{m}:generateContent", ts.base)).body(PROBE_BODY).send().await;
    }
    println!("UI_SANDBOX_URL={}", ts.base);
    println!("UI_SANDBOX_HOME={}", ts.state.env.home.display());
    let secs = std::env::var("LIFTGATE_UI_SANDBOX_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(900);
    tokio::time::sleep(Duration::from_secs(secs)).await;
}
