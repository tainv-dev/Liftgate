use super::oauth::{JwkKey, flex_timestamp_ms, parse_rsa_public_jwk};
use super::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde_json::json;
use std::collections::HashSet;

fn fake_jwt(claims: serde_json::Value) -> String {
    format!("{}.{}.sig", B64.encode(br#"{"alg":"none"}"#), B64.encode(claims.to_string()))
}

fn manager(dir: &tempfile::TempDir) -> SiwcManager {
    SiwcManager::new(dir.path().join("chatgpt-accounts.json"))
}

fn account(id: &str, priority: i64, active: bool) -> Account {
    Account {
        id: id.into(),
        subject: format!("sub-{id}"),
        client_id: CODEX_OAUTH_CLIENT_ID.into(),
        auth_mode: AUTH_MODE_CODEX.into(),
        status: "connected".into(),
        active,
        priority,
        access_token: format!("tok-{id}"),
        refresh_token: format!("rt-{id}"),
        expires_at: Utc::now().timestamp_millis() + 3_600_000,
        ..Default::default()
    }
}

fn seed(m: &SiwcManager, accounts: Vec<Account>) {
    m.mutate_accounts(|a| {
        *a = accounts;
        Ok(())
    })
    .unwrap();
}

#[test]
fn codex_client_version_unlocks_astra() {
    assert_eq!(CODEX_CLI_VERSION, "0.178.0");
    let h = codex_headers("acct", "sess");
    assert!(h.contains(&("user-agent", "codex_cli_rs/0.178.0".into())));
    assert!(h.contains(&("chatgpt-account-id", "acct".into())));
}

#[test]
fn parses_codex_models_including_astra() {
    let raw = json!({"models": [
        {"slug": "gpt-6.3-astra", "display_name": "GPT-6.3-Astra", "visibility": "list", "context_window": 272000,
         "default_reasoning_level": "low",
         "supported_reasoning_levels": [{"effort":"low"},{"effort":"medium"},{"effort":"high"},{"effort":"xhigh"},{"effort":"max"},{"effort":"ultra"},{"effort":"persistent"}],
         "input_modalities": ["text", "image"]},
        {"slug": "hidden-one", "visibility": "hide"},
        {"slug": "gpt-6.3-astra"},
    ], "data": [{"id": "gpt-x"}, {"id": "dall-e"}]});
    let models = parse_chatgpt_models(raw.to_string().as_bytes()).unwrap();
    assert_eq!(models.len(), 2);
    let a = &models[0];
    assert_eq!((a.id.as_str(), a.name.as_str(), a.context_window), ("gpt-6.3-astra", "GPT-6.3-Astra", 272000));
    assert_eq!(a.default_effort, "low");
    assert_eq!(a.reasoning_efforts.last().unwrap(), "persistent");
    assert!(a.reasoning);
    assert_eq!(models[1].id, "gpt-x");
    let v = serde_json::to_value(a).unwrap();
    assert_eq!(v["contextWindow"], 272000);
    assert_eq!(v["reasoningEfforts"][5], "ultra");
}

#[test]
fn astra_defaults_fill_partial_metadata() {
    // Codex shape without metadata, and the /v1/models shape.
    let raw = json!({"models": [{"slug": "gpt-6.3-astra"}, {"slug": "gpt-x", "supported_reasoning_levels": ["low", "medium", "high", "xhigh"]}], "data": [{"id": "GPT-6.3-Astra"}]});
    let models = parse_chatgpt_models(raw.to_string().as_bytes()).unwrap();
    let a = &models[0];
    assert_eq!((a.context_window, a.default_effort.as_str(), a.reasoning), (272_000, "low", true));
    assert!(a.reasoning_efforts.contains(&"ultra".to_string()));
    // Unknown models never default to their most expensive level.
    assert_eq!(models[1].default_effort, "medium");
    assert_eq!(models[2].default_effort, "low", "case-insensitive match for the /v1/models shape");
    // Backend metadata wins over the table.
    let raw = json!({"models": [{"slug": "gpt-6.3-astra", "context_window": 300000, "default_reasoning_level": "high", "supported_reasoning_levels": ["high"]}]});
    let a = &parse_chatgpt_models(raw.to_string().as_bytes()).unwrap()[0];
    assert_eq!((a.context_window, a.default_effort.as_str(), a.reasoning_efforts.len()), (300_000, "high", 1));
}

#[test]
fn jwt_claims_and_flex_timestamps() {
    let t = fake_jwt(json!({"sub":"s1","exp":1700000000,"https://api.openai.com/auth":{"chatgpt_account_id":"acc","chatgpt_plan_type":"plus"},"https://api.openai.com/profile":{"email":"a@b.c"}}));
    let c = extract_openai_jwt_claims(&t);
    assert_eq!((c.subject.as_str(), c.email.as_str(), c.chatgpt_account_id.as_str(), c.plan_type.as_str(), c.exp_unix), ("s1", "a@b.c", "acc", "plus", 1700000000));
    assert_eq!(flex_timestamp_ms(&json!(1700000000)), 1_700_000_000_000);
    assert_eq!(flex_timestamp_ms(&json!(1_700_000_000_123i64)), 1_700_000_000_123);
    assert_eq!(flex_timestamp_ms(&json!("2023-11-14T22:13:20Z")), 1_700_000_000_000);
    assert_eq!(flex_timestamp_ms(&json!({"x":1})), 0);
}

#[test]
fn error_formatting() {
    let e = format_siwc_error(400, br#"{"error":{"code":"refresh_token_reused"}}"#);
    let se = e.downcast_ref::<SiwcError>().unwrap();
    assert_eq!(se.code, "refresh_token_reused");
    assert!(se.message.contains("expired or revoked"));
    let e = format_token_exchange_error(400, br#"{"error":"invalid_request","error_description":"bad\u001b[31m thing"}"#);
    assert_eq!(e.to_string(), "ChatGPT token exchange rejected (HTTP 400, invalid_request): bad[31m thing; please try signing in again.");
    assert!(format_callback_error("access_denied", "").to_string().contains("cancelled or denied"));
}

#[test]
fn classify_errors() {
    let now = Utc::now();
    let (d, scoped, fo, _) = classify_account_error(400, br#"{"error":{"message":"The model is not supported"}}"#, "", 0, now);
    assert_eq!((d, scoped, fo), (MODEL_UNSUPPORTED_LOCK, true, true));
    let body = r#"{"error":{"type":"usage_limit_reached","resets_in_seconds":120}}"#.to_string();
    let (d, _, fo, r) = classify_account_error(429, body.as_bytes(), "", 0, now);
    assert_eq!((d, fo, r.as_str()), (Duration::from_secs(120), true, "usage limit reached"));
    let (d, _, _, _) = classify_account_error(429, b"", "90", 0, now);
    assert_eq!(d, Duration::from_secs(90));
    let (d, _, fo, _) = classify_account_error(422, b"{}", "", 0, now);
    assert_eq!((d, fo), (Duration::ZERO, false));
    let (d, _, _, _) = classify_account_error(503, b"", "", 0, now);
    assert_eq!(d, TRANSIENT_COOLDOWN);
    let (d, _, _, _) = classify_account_error(429, b"", "", 20, now);
    assert_eq!(d, BACKOFF_MAX);
    assert_eq!(format_reset_duration(61_000), "1m 1s");
    assert_eq!(format_reset_duration(-5), "0s");
}

#[tokio::test]
async fn pool_fill_first_and_failover() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    seed(&m, vec![account("b", 2, true), account("a", 1, false)]);
    let none = HashSet::new();
    assert_eq!(m.select_pool_candidate("", "gpt", &none).await.unwrap().account.id, "a");
    let (fo, cd) = m.mark_account_failed("a", "gpt", 429, b"", "");
    assert!(fo && cd >= BACKOFF_BASE);
    assert_eq!(m.select_pool_candidate("", "gpt", &none).await.unwrap().account.id, "b");
    // model-scoped lock only affects that model
    m.mark_account_failed("b", "gpt", 400, br#"{"error":{"code":"model_not_found"}}"#, "");
    let err = m.select_pool_candidate("", "gpt", &none).await.unwrap_err();
    let pe = err.downcast_ref::<PoolExhaustedError>().unwrap();
    assert_eq!(pe.total, 2);
    assert_eq!(m.select_pool_candidate("", "other", &none).await.unwrap().account.id, "b");
    let list = m.list().unwrap();
    assert!(list.iter().find(|a| a.id == "a").unwrap().cooldown_until > 0);
    m.mark_account_success("a", "gpt");
    assert_eq!(m.select_pool_candidate("", "gpt", &none).await.unwrap().account.id, "a");
    m.reset_cooldown("").unwrap();
    // pinned + excluded
    let ex: HashSet<String> = ["a".to_string()].into();
    assert!(m.select_pool_candidate("a", "gpt", &ex).await.is_err());
    assert_eq!(m.select_pool_candidate("", "gpt", &ex).await.unwrap().account.id, "b");
}

#[tokio::test]
async fn pool_round_robin_sticky() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    seed(&m, vec![account("a", 1, true), account("b", 2, false), account("c", 3, false)]);
    m.set_pool_config(PoolConfig { strategy: "round-robin".into(), sticky_limit: 2, ..Default::default() }).unwrap();
    let none = HashSet::new();
    let mut picks = vec![];
    for _ in 0..6 {
        picks.push(m.select_pool_candidate("", "", &none).await.unwrap().account.id);
    }
    assert_eq!(picks, ["a", "a", "b", "b", "c", "c"]);
    assert_eq!(m.pool_config().unwrap().sticky_limit, 2);
    // pool config survives account writes
    m.activate("b").unwrap();
    assert_eq!(m.pool_config().unwrap().strategy, "round-robin");
}

#[tokio::test]
async fn account_ops_and_store_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    seed(&m, vec![account("a", 1, true), account("b", 2, false)]);
    let l = m.set_account_enabled("a", false).unwrap();
    assert!(l.iter().find(|x| x.id == "b").unwrap().active);
    let l = m.reorder_accounts(&["b".into()]).unwrap();
    assert_eq!((l[0].id.as_str(), l[0].priority, l[1].priority), ("b", 1, 2));
    assert!(m.activate("zzz").is_err());
    let l = m.remove("b").await.unwrap();
    assert_eq!(l.len(), 1);
    assert!(l[0].active);
    let raw = std::fs::read_to_string(m.path()).unwrap();
    assert!(raw.contains("\"accessToken\""));
    let summary = serde_json::to_string(&m.list().unwrap()).unwrap();
    assert!(!summary.contains("tok-a"), "summaries must not leak tokens");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(m.path()).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn import_codex_auth_file_variants() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let p = dir.path().join("auth.json");
    std::fs::write(&p, r#"{"OPENAI_API_KEY":"sk-x","tokens":null}"#).unwrap();
    assert!(m.import_codex_auth_file(Some(&p)).unwrap_err().to_string().contains("API key mode"));
    let at = fake_jwt(json!({"sub":"user-1","exp":4102444800i64,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_plan_type":"pro"}}));
    std::fs::write(&p, json!({"tokens":{"access_token":at,"refresh_token":"rt"}}).to_string()).unwrap();
    let s = m.import_codex_auth_file(Some(&p)).unwrap();
    assert!(s.id.starts_with("chatgpt-codex-"));
    assert_eq!((s.plan_type.as_str(), s.auth_mode.as_str(), s.active, s.expires_at), ("pro", "codex", true, 4102444800000));
    // re-import updates the same row
    let s2 = m.import_codex_auth_file(Some(&p)).unwrap();
    assert_eq!(s2.id, s.id);
    assert_eq!(m.list().unwrap().len(), 1);
    assert!(m.import_codex_auth_file(Some(&dir.path().join("missing.json"))).unwrap_err().to_string().contains("codex login"));
}

#[test]
fn parses_codex_usage() {
    let raw = json!({
        "plan_type": "plus",
        "rate_limit": {"limit_reached": false,
            "primary_window": {"used_percent": 42.345, "limit_window_seconds": 18000, "reset_at": 1700000000},
            "secondary_window": {"used_percent": 120, "reset_at": "2030-01-01T00:00:00Z"}},
        "code_review_rate_limit": {"rate_limit": {"limit_reached": true, "primary_window": {"used_percent": 100}}},
        "additional_rate_limits": [{"limit_name": "GPT-5.3-Codex-Spark", "rate_limit": {"primary_window": {"used_percent": 5}}}],
        "rate_limit_reset_credits": {"available_count": 2}
    });
    let u = parse_codex_usage(raw.to_string().as_bytes(), "").unwrap();
    assert_eq!(u.plan_type, "plus");
    assert_eq!(u.quotas["session"].used_pct, 42.3);
    assert_eq!(u.quotas["session"].reset_at, "2023-11-14T22:13:20Z");
    assert_eq!(u.quotas["weekly"].remaining_pct, 0.0);
    assert!(u.review_limit_reached && !u.limit_reached);
    assert_eq!(u.quotas["spark_session"].used_pct, 5.0);
    assert_eq!(u.reset_credits, 2);
    assert!(parse_codex_usage(b"nope", "").is_err());
}

#[test]
fn rejects_weak_jwks() {
    let k = JwkKey { kty: "RSA".into(), n: B64.encode([0xffu8; 128]), e: "AQAB".into(), ..Default::default() };
    assert!(parse_rsa_public_jwk(&k).unwrap_err().to_string().contains("2048"));
}

/// End-to-end Codex OAuth against a mock issuer: PKCE redirect, loopback
/// callback, token exchange, RS256 ID-token verification, persistence and
/// a forced refresh.
#[tokio::test]
async fn codex_oauth_flow_against_mock_issuer() {
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use rsa::pkcs1v15::SigningKey;
    use rsa::signature::{SignatureEncoding, Signer};
    use rsa::traits::PublicKeyParts;

    let key = rsa::RsaPrivateKey::new(&mut rand_core06::OsRng, 2048).unwrap();
    let pubk = key.to_public_key();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let iss = issuer.clone();
    let jwk = json!({"keys":[{"kty":"RSA","alg":"RS256","use":"sig","kid":"k1","n":B64.encode(pubk.n().to_bytes_be()),"e":B64.encode(pubk.e().to_bytes_be())}]});
    let signer = SigningKey::<sha2::Sha256>::new(key);
    let mint = move |sub: &str| {
        let now = Utc::now().timestamp();
        let h = B64.encode(br#"{"alg":"RS256","kid":"k1"}"#);
        let c = B64.encode(
            json!({"iss": iss, "sub": sub, "aud": CODEX_OAUTH_CLIENT_ID, "email":"me@example.test","iat":now,"exp":now+3600,
            "https://api.openai.com/auth":{"chatgpt_account_id":"ws-1","chatgpt_plan_type":"plus"}})
            .to_string(),
        );
        let sig = signer.sign(format!("{h}.{c}").as_bytes()).to_bytes();
        format!("{h}.{c}.{}", B64.encode(sig))
    };
    let iss2 = issuer.clone();
    let app =
        Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(move || async move {
                    Json(json!({"issuer": iss2, "authorization_endpoint": format!("{iss2}/authorize"), "token_endpoint": format!("{iss2}/token"), "jwks_uri": format!("{iss2}/jwks")}))
                }),
            )
            .route("/jwks", get(move || async move { Json(jwk) }))
            .route(
                "/token",
                post(move |body: String| async move {
                    let id = mint("user-42");
                    if body.contains("grant_type=authorization_code") {
                        assert!(body.contains("code=the-code") && body.contains("code_verifier="));
                        Json(json!({"access_token": id, "refresh_token": "rt-1", "id_token": id, "token_type": "Bearer", "expires_in": 3600}))
                    } else {
                        assert!(body.contains("refresh_token=rt-1"));
                        Json(json!({"access_token": "fresh", "refresh_token": "rt-2", "token_type": "Bearer", "expires_in": 3600, "earliest_refresh_at": 0}))
                    }
                }),
            );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let mut m = manager(&dir);
    m.issuer = issuer;
    m.codex_callback_addr = "127.0.0.1:0".into();
    let m = Arc::new(m);
    let opener: BrowserOpener = Arc::new(|auth_url: &str| {
        let u = url::Url::parse(auth_url).unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], CODEX_OAUTH_CLIENT_ID);
        assert_eq!(q["code_challenge_method"], "S256");
        let cb = format!("{}?code=the-code&state={}", q["redirect_uri"], q["state"]);
        let bad = format!("{}?code=x&state=wrong", q["redirect_uri"]);
        tokio::runtime::Handle::current().spawn(async move {
            assert_eq!(reqwest::get(&bad).await.unwrap().status(), 400);
            assert_eq!(reqwest::get(&cb).await.unwrap().status(), 200);
        });
        Ok(())
    });
    let st = m.begin_sign_in("", false, "codex", Some(opener)).unwrap();
    assert_eq!(st.status, "starting");
    assert!(m.begin_sign_in("", false, "codex", None).is_err(), "only one flow at a time");
    let mut status = m.sign_in_status();
    for _ in 0..200 {
        if status.status == "success" || status.status == "error" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        status = m.sign_in_status();
    }
    assert_eq!(status.status, "success", "{}", status.error);
    let acc = status.account.unwrap();
    assert_eq!((acc.email.as_str(), acc.plan_type.as_str(), acc.active), ("me@example.test", "plus", true));
    assert!(!m.sign_in_in_progress());

    let ti = m.token_for_account("").await.unwrap();
    assert_eq!(ti.chatgpt_account_id, "ws-1");
    let refreshed = m.refresh_token_for_account(&acc.id, &ti.access_token).await.unwrap();
    assert_eq!(refreshed.access_token, "fresh");
    let raw = std::fs::read_to_string(m.path()).unwrap();
    assert!(raw.contains("rt-2"));
}

#[tokio::test]
async fn cancel_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = manager(&dir);
    m.issuer = "http://127.0.0.1:9".into(); // discovery will fail or hang; cancel wins either way
    let m = Arc::new(m);
    m.begin_sign_in("", false, "siwc", Some(Arc::new(|_: &str| Ok(())))).unwrap();
    m.cancel_sign_in();
    for _ in 0..200 {
        if !m.sign_in_in_progress() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let st = m.sign_in_status();
    assert!(matches!(st.status.as_str(), "cancelled" | "error"), "{st:?}");
    assert!(!m.cancel_sign_in());
}

#[test]
fn wake_idle_detection() {
    let usage = |session: f64, weekly_left: f64, reached: bool| {
        let mut u = ChatGPTAccountUsage { status: "ok".into(), limit_reached: reached, ..Default::default() };
        u.quotas.insert("session".into(), QuotaWindow { used_pct: session, remaining_pct: 100.0 - session, ..Default::default() });
        u.quotas.insert("weekly".into(), QuotaWindow { remaining_pct: weekly_left, ..Default::default() });
        u
    };
    assert!(session_window_idle(&usage(0.0, 50.0, false)));
    assert!(!session_window_idle(&usage(1.0, 50.0, false)));
    assert!(!session_window_idle(&usage(0.0, 0.0, false)));
    assert!(!session_window_idle(&usage(0.0, 50.0, true)));
    let mut unknown = usage(0.0, 50.0, false);
    unknown.status = "unavailable".into();
    assert!(!session_window_idle(&unknown));
    assert!(!session_window_idle(&ChatGPTAccountUsage { status: "ok".into(), ..Default::default() }));
}

#[test]
fn wake_running_window_detection() {
    let now = chrono::Utc::now();
    let w = |reset: chrono::DateTime<chrono::Utc>| QuotaWindow { reset_at: reset.to_rfc3339(), window_seconds: 18000, ..Default::default() };
    let ms = now.timestamp_millis();
    // Idle: reset is a full window away.
    assert!(!window_already_running(&w(now + chrono::Duration::seconds(18000)), ms));
    // Woken 5 minutes ago and still 0%: the reset stays fixed.
    assert!(window_already_running(&w(now + chrono::Duration::seconds(18000 - 300)), ms));
    // Unknown or past reset: not proof of a running window.
    assert!(!window_already_running(&QuotaWindow::default(), ms));
    assert!(!window_already_running(&w(now - chrono::Duration::seconds(10)), ms));
}
