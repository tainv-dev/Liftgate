//! OIDC discovery, token exchange, RS256 ID-token verification and the
//! loopback PKCE sign-in flow.

use super::*;
use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use http::{HeaderMap, Method, StatusCode, header};
use rand::RngCore;
use rsa::pkcs1v15::{Signature, VerifyingKey};
use rsa::signature::Verifier;
use rsa::{BigUint, RsaPublicKey, traits::PublicKeyParts};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct OidcMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    pub revocation_endpoint: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct JwkKey {
    pub kty: String,
    pub alg: String,
    #[serde(rename = "use")]
    pub use_: String,
    pub key_ops: Vec<String>,
    pub kid: String,
    pub n: String,
    pub e: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct JwksDoc {
    pub keys: Vec<JwkKey>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub id_token: String,
    pub token_type: String,
    pub expires_in: i64,
    /// unix ms
    pub earliest_refresh_at: i64,
    pub scope: String,
}

/// earliest_refresh_at arrives as unix seconds, unix ms, a numeric string or
/// RFC3339; normalize to unix ms (unknown shapes → 0, never an error).
pub(crate) fn flex_timestamp_ms(v: &Value) -> i64 {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                return 0;
            }
            if let Ok(t) = DateTime::parse_from_rfc3339(s) {
                return t.timestamp_millis();
            }
            s.parse::<f64>().ok()
        }
        _ => None,
    };
    match n {
        Some(f) => {
            let v = f as i64;
            if v > 0 && v < 1_000_000_000_000 { v * 1000 } else { v }
        }
        None => 0,
    }
}

impl TokenResponse {
    fn from_json(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        Self {
            access_token: s("access_token"),
            refresh_token: s("refresh_token"),
            id_token: s("id_token"),
            token_type: s("token_type"),
            expires_in: v.get("expires_in").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64,
            earliest_refresh_at: v.get("earliest_refresh_at").map(flex_timestamp_ms).unwrap_or(0),
            scope: s("scope"),
        }
    }
}

pub(crate) struct IdClaims {
    pub subject: String,
    pub email: String,
    pub name: String,
}

pub(crate) fn random_base64url(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::rng().fill_bytes(&mut b);
    B64.encode(b)
}

pub(crate) fn random_uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

pub(crate) fn s256_challenge(verifier: &str) -> String {
    B64.encode(Sha256::digest(verifier.as_bytes()))
}

pub(crate) fn subject_hash(sub: &str) -> String {
    hex::encode(Sha256::digest(sub.as_bytes()))
}

fn audience_includes(aud: &Value, client_id: &str) -> bool {
    match aud {
        Value::String(s) => s == client_id,
        Value::Array(a) => a.iter().any(|v| v.as_str() == Some(client_id)),
        _ => false,
    }
}

pub(crate) fn parse_rsa_public_jwk(k: &JwkKey) -> Result<RsaPublicKey> {
    let nb = B64.decode(k.n.trim_end_matches('=')).ok().filter(|b| !b.is_empty()).ok_or_else(|| anyhow!("RSA JWK modulus invalid"))?;
    let n = BigUint::from_bytes_be(&nb);
    if n.bits() < 2048 {
        bail!("RSA JWK modulus < 2048 bits");
    }
    let eb = B64.decode(k.e.trim_end_matches('=')).ok().filter(|b| !b.is_empty() && b.len() <= 4).ok_or_else(|| anyhow!("RSA JWK exponent invalid"))?;
    let e = eb.iter().fold(0u64, |acc, b| (acc << 8) | *b as u64);
    if !(3..=(1u64 << 31) - 1).contains(&e) {
        bail!("RSA JWK exponent out of range");
    }
    let key = RsaPublicKey::new(n, BigUint::from(e)).map_err(|e| anyhow!("RSA JWK invalid: {e}"))?;
    debug_assert!(key.n().bits() >= 2048);
    Ok(key)
}

fn form_body(form: &[(&str, String)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form.iter().map(|(k, v)| (*k, v.as_str()))).finish()
}

async fn read_limited(resp: reqwest::Response, limit: usize) -> Vec<u8> {
    let mut body = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
    body.truncate(limit);
    body
}

impl SiwcManager {
    pub(crate) async fn discover(&self) -> Result<OidcMetadata> {
        if let Some(m) = self.metadata.lock().clone() {
            return Ok(m);
        }
        let url = format!("{}/.well-known/openid-configuration", self.issuer.trim_end_matches('/'));
        let resp = self.http.get(&url).send().await.map_err(|e| anyhow!("fetch ChatGPT OIDC config: {e}"))?;
        let status = resp.status().as_u16();
        let body = read_limited(resp, 1 << 20).await;
        if status >= 400 {
            return Err(format_siwc_error(status, &body));
        }
        let meta: OidcMetadata = crate::jsonutil::from_slice_lenient(&body).map_err(|e| anyhow!("parse ChatGPT OIDC config: {e}"))?;
        if meta.issuer != self.issuer {
            bail!("ChatGPT OIDC issuer mismatch");
        }
        let issuer = url::Url::parse(&self.issuer)?;
        let mut endpoints = vec![&meta.authorization_endpoint, &meta.token_endpoint, &meta.jwks_uri];
        if !meta.revocation_endpoint.trim().is_empty() {
            endpoints.push(&meta.revocation_endpoint);
        }
        for raw in endpoints {
            let ok = url::Url::parse(raw).is_ok_and(|u| {
                u.scheme() == issuer.scheme()
                    && u.host_str().map(|h| h.to_ascii_lowercase()) == issuer.host_str().map(|h| h.to_ascii_lowercase())
                    && u.port_or_known_default() == issuer.port_or_known_default()
            });
            if !ok {
                bail!("untrusted ChatGPT OIDC endpoint {raw:?}");
            }
        }
        *self.metadata.lock() = Some(meta.clone());
        Ok(meta)
    }

    pub(crate) async fn exchange_tokens(&self, form: &[(&str, String)]) -> Result<TokenResponse> {
        let meta = self.discover().await?;
        let resp = self
            .http
            .post(&meta.token_endpoint)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form_body(form))
            .send()
            .await
            .map_err(|e| anyhow!("ChatGPT token exchange failed: {e}"))?;
        let status = resp.status().as_u16();
        let body = read_limited(resp, 1 << 20).await;
        if status >= 400 {
            return Err(format_token_exchange_error(status, &body));
        }
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let mut tok = TokenResponse::from_json(&v);
        if tok.access_token.is_empty() {
            bail!("ChatGPT returned an incomplete token response");
        }
        if !tok.token_type.is_empty() && !tok.token_type.eq_ignore_ascii_case("bearer") {
            bail!("ChatGPT returned an unsupported token type");
        }
        if tok.expires_in <= 0 {
            let c = extract_openai_jwt_claims(&tok.access_token);
            let now = (self.now)().timestamp();
            tok.expires_in = if c.exp_unix > now { c.exp_unix - now } else { 3600 };
        }
        Ok(tok)
    }

    pub(crate) async fn revoke_best_effort(&self, client_id: &str, refresh_token: &str) -> Result<()> {
        let fut = async {
            let meta = self.discover().await?;
            if meta.revocation_endpoint.is_empty() {
                return Ok(());
            }
            let form = [("client_id", client_id.to_string()), ("token", refresh_token.to_string()), ("token_type_hint", "refresh_token".to_string())];
            self.http.post(&meta.revocation_endpoint).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(form_body(&form)).send().await?;
            Ok(())
        };
        tokio::time::timeout(Duration::from_secs(10), fut).await.unwrap_or(Ok(()))
    }

    pub(crate) async fn verify_id_token(&self, id_token: &str, client_id: &str, expected_nonce: &str, now: DateTime<Utc>) -> Result<IdClaims> {
        let parts: Vec<&str> = id_token.split('.').collect();
        if parts.len() != 3 {
            bail!("invalid ChatGPT ID token format");
        }
        let hdr = B64.decode(parts[0]).map_err(|_| anyhow!("invalid ChatGPT ID token header"))?;
        let claims_raw = B64.decode(parts[1]).map_err(|_| anyhow!("invalid ChatGPT ID token claims"))?;
        let sig = B64.decode(parts[2]).map_err(|_| anyhow!("invalid ChatGPT ID token signature"))?;
        let hdr: Value = serde_json::from_slice(&hdr).unwrap_or(Value::Null);
        if hdr.get("alg").and_then(|v| v.as_str()) != Some("RS256") {
            bail!("unsupported ChatGPT ID token algorithm");
        }
        let kid = hdr.get("kid").and_then(|v| v.as_str()).unwrap_or("");
        let key = self.find_jwks_key(kid).await?;
        let vk = VerifyingKey::<Sha256>::new(key);
        let sig = Signature::try_from(sig.as_slice()).map_err(|_| anyhow!("ChatGPT ID token signature verification failed"))?;
        vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).map_err(|_| anyhow!("ChatGPT ID token signature verification failed"))?;

        let c: Value = serde_json::from_slice(&claims_raw).map_err(|_| anyhow!("invalid ChatGPT ID token claims JSON"))?;
        let s = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let f = |k: &str| c.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let sub = s("sub");
        if s("iss") != self.issuer || sub.is_empty() {
            bail!("ChatGPT ID token issuer/subject mismatch");
        }
        let aud = c.get("aud").cloned().unwrap_or(Value::Null);
        if !audience_includes(&aud, client_id) {
            bail!("ChatGPT ID token audience mismatch");
        }
        let azp = s("azp");
        if aud.as_array().is_some_and(|a| a.len() > 1) && azp != client_id {
            bail!("ChatGPT ID token missing matching azp for multi-audience token");
        }
        if !azp.is_empty() && azp != client_id {
            bail!("ChatGPT ID token azp mismatch");
        }
        if !expected_nonce.is_empty() && s("nonce") != expected_nonce {
            bail!("ChatGPT ID token nonce mismatch");
        }
        let sec = now.timestamp() as f64;
        let skew = CLOCK_SKEW_SECS as f64;
        let (exp, iat, nbf) = (f("exp"), f("iat"), f("nbf"));
        if exp <= sec - skew || iat > sec + skew || (nbf > 0.0 && nbf > sec + skew) {
            bail!("ChatGPT ID token expired or system clock is skewed by more than 5 minutes");
        }
        Ok(IdClaims { subject: sub, email: s("email"), name: s("name") })
    }

    async fn find_jwks_key(&self, kid: &str) -> Result<RsaPublicKey> {
        let pick = |doc: &JwksDoc| -> Option<RsaPublicKey> {
            let eligible: Vec<&JwkKey> = doc
                .keys
                .iter()
                .filter(|k| k.kty == "RSA" && (k.alg.is_empty() || k.alg == "RS256") && (k.use_.is_empty() || k.use_ == "sig"))
                .filter(|k| k.key_ops.is_empty() || k.key_ops.iter().any(|o| o == "verify"))
                .filter(|k| kid.is_empty() || k.kid == kid)
                .collect();
            if eligible.is_empty() || (kid.is_empty() && eligible.len() != 1) {
                return None;
            }
            parse_rsa_public_jwk(eligible[0]).ok()
        };
        if let Some(k) = self.jwks.lock().as_ref().and_then(pick) {
            return Ok(k);
        }
        let meta = self.discover().await?;
        let resp = self.http.get(&meta.jwks_uri).send().await.map_err(|e| anyhow!("fetch ChatGPT JWKS: {e}"))?;
        let status = resp.status().as_u16();
        let body = read_limited(resp, 1 << 20).await;
        if status >= 400 {
            return Err(format_siwc_error(status, &body));
        }
        let doc: JwksDoc = crate::jsonutil::from_slice_lenient(&body).map_err(|e| anyhow!("parse ChatGPT JWKS: {e}"))?;
        let key = pick(&doc);
        *self.jwks.lock() = Some(doc);
        key.ok_or_else(|| anyhow!("no matching RSA signing key found in ChatGPT JWKS"))
    }

    /// Opens a loopback callback listener, sends the browser to the OAuth
    /// authorization endpoint with PKCE, waits for the callback, verifies the
    /// ID token against JWKS and persists the account.
    pub(crate) async fn run_sign_in(
        &self,
        tok: &CancelToken,
        existing_id: &str,
        reconsent: bool,
        mode: &str,
        opener: Option<BrowserOpener>,
        on_url: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<AccountSummary> {
        tokio::select! {
            r = self.run_sign_in_inner(existing_id, reconsent, mode, opener, on_url) => r,
            _ = tok.cancelled() => Err(anyhow!("ChatGPT sign-in timed out or was cancelled")),
        }
    }

    async fn run_sign_in_inner(&self, existing_id: &str, reconsent: bool, mode: &str, opener: Option<BrowserOpener>, on_url: &(dyn Fn(&str) + Send + Sync)) -> Result<AccountSummary> {
        let meta = self.discover().await?;
        let existing = if existing_id.is_empty() { None } else { Some(self.read_store()?.accounts.into_iter().find(|a| a.id == existing_id).ok_or_else(|| not_found(existing_id))?) };
        let state = random_base64url(32);
        let nonce = random_base64url(32);
        let verifier = random_base64url(32);
        let mut host_id = format!("urn:uuid:{}", random_uuid_v4());
        let mut previous_client_id = String::new();
        if let Some(e) = &existing {
            if !e.host_id.is_empty() {
                host_id = e.host_id.clone();
            }
            previous_client_id = e.client_id.clone();
        }

        let is_codex = mode == AUTH_MODE_CODEX;
        let listen = if is_codex { self.codex_callback_addr.clone() } else { "127.0.0.1:0".to_string() };
        let listener = tokio::net::TcpListener::bind(&listen).await.map_err(|e| {
            if is_codex {
                anyhow!("cannot listen on {listen} for the Codex OAuth callback (another Codex CLI login may be running): {e} — stop it and retry, or import an existing login via `liftgate chatgpt import-codex`")
            } else {
                anyhow!("listen loopback callback: {e}")
            }
        })?;
        let callback_host = listener.local_addr()?.to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let cb = Arc::new(Callback {
            state: state.clone(),
            is_codex,
            callback_host: callback_host.clone(),
            callback_port: listener.local_addr()?.port().to_string(),
            previous_client_id: previous_client_id.clone(),
            tx: Mutex::new(Some(tx)),
        });
        let app = axum::Router::new().route("/auth/callback", axum::routing::any(callback_handler)).with_state(cb);
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _server = AbortOnDrop(server);

        let redirect_uri = if is_codex && callback_host == CODEX_CALLBACK_ADDR { CODEX_REDIRECT_URI.to_string() } else { format!("http://{callback_host}/auth/callback") };
        let mut auth_url = url::Url::parse(&meta.authorization_endpoint)?;
        {
            let mut q = auth_url.query_pairs_mut();
            q.clear();
            if is_codex {
                q.append_pair("client_id", CODEX_OAUTH_CLIENT_ID)
                    .append_pair("response_type", "code")
                    .append_pair("redirect_uri", &redirect_uri)
                    .append_pair("scope", "openid profile email offline_access")
                    .append_pair("state", &state)
                    .append_pair("code_challenge_method", "S256")
                    .append_pair("code_challenge", &s256_challenge(&verifier))
                    .append_pair("id_token_add_organizations", "true")
                    .append_pair("codex_cli_simplified_flow", "true")
                    .append_pair("originator", CODEX_ORIGINATOR);
            } else {
                let cid = if previous_client_id.is_empty() {
                    q.append_pair("agent_name_hint", "liftgate");
                    "dynamic_agent_client"
                } else {
                    previous_client_id.as_str()
                };
                q.append_pair("client_id", cid)
                    .append_pair("response_type", "code")
                    .append_pair("redirect_uri", &redirect_uri)
                    .append_pair("scope", &format!("openid profile email offline_access resource.invoke {SIWC_SHARING_SCOPE}"))
                    .append_pair("resource", &self.resource_url)
                    .append_pair("state", &state)
                    .append_pair("nonce", &nonce)
                    .append_pair("code_challenge_method", "S256")
                    .append_pair("code_challenge", &s256_challenge(&verifier));
                if self.send_host_id {
                    q.append_pair("ext_agent_host_id", &host_id);
                }
            }
            if let Some(e) = existing.as_ref().filter(|e| !e.email.is_empty()) {
                q.append_pair("login_hint", &e.email);
            }
            if reconsent {
                q.append_pair("prompt", "consent");
            }
        }
        let auth_url = auth_url.to_string();
        on_url(&auth_url);
        let opener = opener.or_else(|| self.browser_opener.clone());
        match opener {
            Some(f) => {
                let u = auth_url.clone();
                tokio::task::spawn_blocking(move || f(&u)).await?
            }
            None => open_external_url(&auth_url),
        }
        .map_err(|e| anyhow!("open browser for ChatGPT sign-in: {e}"))?;

        let (code, client_id) = rx.await.map_err(|_| anyhow!("ChatGPT sign-in callback listener stopped"))??;

        let mut form = vec![("grant_type", "authorization_code".to_string()), ("code", code), ("client_id", client_id.clone()), ("code_verifier", verifier), ("redirect_uri", redirect_uri)];
        if !is_codex {
            form.push(("resource", self.resource_url.clone()));
        }
        let tok = self.exchange_tokens(&form).await?;

        // The Codex simplified flow sends no nonce; PKCE + state protect it.
        let expected_nonce = if is_codex { "" } else { nonce.as_str() };
        let (subject, mut email, mut name) = match self.verify_id_token(&tok.id_token, &client_id, expected_nonce, (self.now)()).await {
            Ok(c) => (c.subject, c.email, c.name),
            Err(e) => {
                if !is_codex || !tok.id_token.is_empty() {
                    return Err(e);
                }
                let c = extract_openai_jwt_claims(&tok.access_token);
                if c.subject.is_empty() {
                    return Err(e);
                }
                (c.subject, c.email, c.name)
            }
        };
        if let Some(e) = &existing
            && !e.subject.is_empty()
            && e.subject != subject
        {
            bail!("signed-in ChatGPT account does not match the existing row");
        }
        let scopes: Vec<String> = tok.scope.split_whitespace().map(String::from).collect();
        let sharing = scopes.iter().any(|s| s == SIWC_SHARING_SCOPE);
        let now_ms = self.now_ms();
        let mut acc = Account {
            id: format!("chatgpt-{}", &subject_hash(&subject)[..10]),
            subject: subject.clone(),
            client_id,
            host_id,
            auth_mode: mode.into(),
            status: "connected".into(),
            scopes,
            sharing_enabled: sharing,
            access_token: tok.access_token.clone(),
            refresh_token: tok.refresh_token.clone(),
            expires_at: now_ms + tok.expires_in * 1000,
            earliest_refresh_at: tok.earliest_refresh_at,
            updated_at: Some((self.now)()),
            ..Default::default()
        };
        if is_codex {
            let c = extract_openai_jwt_claims(&tok.access_token);
            let ic = extract_openai_jwt_claims(&tok.id_token);
            acc.id = format!("chatgpt-codex-{}", &subject_hash(&subject)[..10]);
            acc.chatgpt_account_id = first_non_empty(&[&c.chatgpt_account_id, &ic.chatgpt_account_id]).into();
            acc.plan_type = first_non_empty(&[&c.plan_type, &ic.plan_type]).into();
            email = first_non_empty(&[&email, &c.email, &ic.email]).into();
            name = first_non_empty(&[&name, &c.name, &ic.name]).into();
            acc.sharing_enabled = true;
            if acc.scopes.is_empty() {
                acc.scopes = ["openid", "profile", "email", "offline_access"].map(String::from).to_vec();
            }
            let exp = if c.exp_unix != 0 { c.exp_unix } else { ic.exp_unix };
            if tok.expires_in <= 0 && exp > 0 {
                acc.expires_at = exp * 1000;
            }
        }
        acc.email = email;
        acc.name = name;
        if let Some(e) = &existing {
            acc.id = e.id.clone();
        }
        self.upsert_account(acc)
    }
}

struct Callback {
    state: String,
    is_codex: bool,
    callback_host: String,
    callback_port: String,
    previous_client_id: String,
    tx: Mutex<Option<CallbackSender>>,
}

impl Callback {
    /// The Codex CLI registers http://localhost:1455/... while we listen on
    /// 127.0.0.1:1455, so accept loopback aliases on the same port.
    fn host_ok(&self, host: &str) -> bool {
        if host == self.callback_host {
            return true;
        }
        if !self.is_codex {
            return false;
        }
        match host.rsplit_once(':') {
            Some((h, p)) => p == self.callback_port && matches!(h, "localhost" | "127.0.0.1" | "[::1]"),
            None => false,
        }
    }
}

const CALLBACK_HTML: &str = r#"<!doctype html><meta charset="utf-8"><title>liftgate — ChatGPT Sign-In</title><body style="font-family:system-ui;padding:2rem;background:#0b1020;color:#e2e8f0"><h2>Authorization received</h2><p>You can close this tab and return to <strong>liftgate</strong> / Antigravity.</p><script>history.replaceState(null,"","/auth/complete")</script></body>"#;

async fn callback_handler(State(cb): State<Arc<Callback>>, method: Method, headers: HeaderMap, RawQuery(raw): RawQuery) -> Response {
    let base = [(header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer")];
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if method != Method::GET || !cb.host_ok(host) {
        return (StatusCode::NOT_FOUND, base, "Not found").into_response();
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes()).into_owned().collect();
    let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let states: Vec<&String> = pairs.iter().filter(|(k, _)| k == "state").map(|(_, v)| v).collect();
    let state_ok = states.len() == 1 && constant_time_eq(states[0].as_bytes(), cb.state.as_bytes());
    if !state_ok {
        return (StatusCode::BAD_REQUEST, base, "Invalid OAuth state").into_response();
    }
    if let Some(tx) = cb.tx.lock().take() {
        let result = (|| {
            let err = get("error");
            if !err.is_empty() {
                return Err(format_callback_error(&err, &get("error_description")));
            }
            let code = get("code");
            if code.is_empty() {
                bail!("ChatGPT authorization callback returned no code");
            }
            if cb.is_codex {
                return Ok((code, CODEX_OAUTH_CLIENT_ID.to_string()));
            }
            let mut cid = get("client_id");
            if cid.is_empty() {
                cid = cb.previous_client_id.clone();
            }
            if cid.is_empty() || cid == "dynamic_agent_client" || (!cb.previous_client_id.is_empty() && cb.previous_client_id != cid) {
                bail!("ChatGPT did not complete dynamic client registration");
            }
            Ok((code, cid))
        })();
        let _ = tx.send(result);
    }
    (StatusCode::OK, base, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], CALLBACK_HTML).into_response()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Delivers (code, state) from the loopback callback to the waiting flow.
type CallbackSender = tokio::sync::oneshot::Sender<Result<(String, String)>>;
