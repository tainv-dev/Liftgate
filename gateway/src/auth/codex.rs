//! Codex CLI OAuth ("Sign in with ChatGPT" as the official Codex CLI does it):
//! works on Free/Plus/Pro and talks to chatgpt.com/backend-api/codex.

use super::oauth::subject_hash;
use super::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde_json::Value;

pub const AUTH_MODE_CODEX: &str = "codex";
pub const AUTH_MODE_SIWC: &str = "siwc";

pub const CODEX_OAUTH_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const CODEX_CALLBACK_ADDR: &str = "127.0.0.1:1455";
pub const CODEX_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
pub const DEFAULT_CODEX_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";
/// The Codex backend filters `/models` by each model's minimal_client_version,
/// so this must track the current Codex CLI release. 0.167.1 hid
/// gpt-6.3-astra (needs >= 0.177.0); 0.178.0 is the latest release.
pub const CODEX_CLI_VERSION: &str = "0.178.0";
pub const CODEX_ORIGINATOR: &str = "codex_cli_rs";

/// Normalized, secret-free model metadata for CLI/API/UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatGPTModelInfo {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub context_window: i64,
    pub reasoning: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_effort: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
}

/// Headers the Codex backend expects from the official CLI.
pub fn codex_headers(account_id: &str, session_id: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("originator", CODEX_ORIGINATOR.to_string()), ("user-agent", format!("{CODEX_ORIGINATOR}/{CODEX_CLI_VERSION}")), ("version", CODEX_CLI_VERSION.to_string())];
    if !session_id.is_empty() {
        h.push(("session_id", session_id.to_string()));
    }
    if !account_id.is_empty() {
        h.push(("chatgpt-account-id", account_id.to_string()));
    }
    h
}

pub fn apply_codex_headers(mut rb: reqwest::RequestBuilder, account_id: &str, session_id: &str) -> reqwest::RequestBuilder {
    for (k, v) in codex_headers(account_id, session_id) {
        rb = rb.header(k, v);
    }
    rb
}

#[derive(Debug, Clone, Default)]
pub struct OpenAIJwtClaims {
    pub subject: String,
    pub email: String,
    pub name: String,
    pub chatgpt_account_id: String,
    pub plan_type: String,
    pub exp_unix: i64,
}

/// Decodes JWT claims for metadata only. The signature is NOT verified: these
/// claims never grant access; the token came from verified-TLS OAuth.
pub fn extract_openai_jwt_claims(token: &str) -> OpenAIJwtClaims {
    let mut out = OpenAIJwtClaims::default();
    let parts: Vec<&str> = token.trim().split('.').collect();
    if parts.len() != 3 {
        return out;
    }
    let Ok(raw) = B64.decode(parts[1].trim_end_matches('=')) else { return out };
    let Ok(c) = serde_json::from_slice::<Value>(&raw) else { return out };
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let auth = c.get("https://api.openai.com/auth").cloned().unwrap_or(Value::Null);
    let profile = c.get("https://api.openai.com/profile").cloned().unwrap_or(Value::Null);
    out.subject = s(&c, "sub");
    out.email = first_non_empty(&[&s(&c, "email"), &s(&profile, "email")]).into();
    out.name = first_non_empty(&[&s(&c, "name"), &s(&profile, "name")]).into();
    out.chatgpt_account_id = s(&auth, "chatgpt_account_id");
    out.plan_type = s(&auth, "chatgpt_plan_type");
    out.exp_unix = c.get("exp").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
    out
}

/// Accepts ["low","medium"] or [{"effort":"low"},…].
pub fn parse_reasoning_efforts(raw: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = raw else { return vec![] };
    items
        .iter()
        .filter_map(|it| match it {
            Value::String(s) => Some(s.as_str()),
            Value::Object(o) => o.get("effort").and_then(|e| e.as_str()),
            _ => None,
        })
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Metadata for subscription models the backend may describe only partly
/// (or not at all, e.g. in the OpenAI /v1/models shape).
pub struct KnownModel {
    pub id: &'static str,
    pub context_window: i64,
    pub default_effort: &'static str,
    pub efforts: &'static [&'static str],
}

pub const KNOWN_MODELS: &[KnownModel] =
    &[KnownModel { id: "gpt-6.3-astra", context_window: 272_000, default_effort: "low", efforts: &["low", "medium", "high", "xhigh", "max", "ultra", "persistent"] }];

pub fn known_model(id: &str) -> Option<&'static KnownModel> {
    let id = id.trim().to_lowercase();
    KNOWN_MODELS.iter().find(|k| k.id == id)
}

/// Fills fields the backend left empty from [`KNOWN_MODELS`].
fn apply_known_defaults(m: &mut ChatGPTModelInfo) {
    let Some(k) = known_model(&m.id) else { return };
    if m.context_window <= 0 {
        m.context_window = k.context_window;
    }
    if m.reasoning_efforts.is_empty() {
        m.reasoning_efforts = k.efforts.iter().map(|e| e.to_string()).collect();
    }
    if m.default_effort.is_empty() {
        m.default_effort = k.default_effort.into();
    }
    m.reasoning = true;
}

/// Default effort when the backend names none: medium when offered (never
/// the most expensive level), else the first one.
fn fallback_effort(efforts: &[String]) -> String {
    if efforts.iter().any(|e| e == "medium") { "medium".into() } else { efforts.first().cloned().unwrap_or_default() }
}

/// Normalizes both model list shapes:
///   - Codex backend: {"models":[{slug, display_name, visibility, context_window,
///     default_reasoning_level, supported_reasoning_levels, input_modalities}]}
///   - OpenAI /v1/models: {"data":[{id, display_name?, name?}]} (gpt-/o3/o4/codex only)
pub fn parse_chatgpt_models(raw: &[u8]) -> Result<Vec<ChatGPTModelInfo>> {
    let doc: Value = serde_json::from_slice(raw).map_err(|_| anyhow!("invalid /models JSON from ChatGPT"))?;
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for m in doc.get("models").and_then(|v| v.as_array()).into_iter().flatten() {
        let vis = s(m, "visibility").to_lowercase();
        if vis == "hide" || vis == "hidden" {
            continue;
        }
        let id = first_non_empty(&[&s(m, "slug"), &s(m, "id")]).to_string();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let name = first_non_empty(&[&s(m, "display_name"), &s(m, "name"), &id]).to_string();
        let mut efforts = parse_reasoning_efforts(m.get("supported_reasoning_efforts"));
        if efforts.is_empty() {
            efforts = parse_reasoning_efforts(m.get("supported_reasoning_levels"));
        }
        let mut default_effort = s(m, "default_reasoning_level").to_lowercase();
        let reasoning = !efforts.is_empty() || !default_effort.is_empty();
        if default_effort.is_empty() && known_model(&id).is_none() {
            default_effort = fallback_effort(&efforts);
        }
        let mut inputs: Vec<String> =
            m.get("input_modalities").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|x| x.as_str()).map(|x| x.trim().to_lowercase()).filter(|x| x == "text" || x == "image").collect();
        if inputs.is_empty() {
            inputs = vec!["text".into(), "image".into()];
        }
        let mut info = ChatGPTModelInfo { id, name, context_window: m.get("context_window").and_then(|v| v.as_i64()).unwrap_or(0), reasoning, reasoning_efforts: efforts, default_effort, inputs };
        apply_known_defaults(&mut info);
        out.push(info);
    }
    for m in doc.get("data").and_then(|v| v.as_array()).into_iter().flatten() {
        let id = s(m, "id");
        let low = id.to_lowercase();
        if id.is_empty() || seen.contains(&id) {
            continue;
        }
        if !(low.starts_with("gpt-") || low.starts_with("o3") || low.starts_with("o4") || low.contains("codex")) {
            continue;
        }
        seen.insert(id.clone());
        let name = first_non_empty(&[&s(m, "display_name"), &s(m, "name"), &id]).to_string();
        let mut info = ChatGPTModelInfo { id, name, reasoning: true, inputs: vec!["text".into(), "image".into()], ..Default::default() };
        apply_known_defaults(&mut info);
        out.push(info);
    }
    Ok(out)
}

impl SiwcManager {
    /// Imports an existing Codex CLI login (~/.codex/auth.json). The HTTP API
    /// only ever passes None (never a client-supplied path).
    pub fn import_codex_auth_file(&self, path: Option<&Path>) -> Result<AccountSummary> {
        let path = match path {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => fsutil::home_dir().ok_or_else(|| anyhow!("resolve home directory"))?.join(".codex").join("auth.json"),
        };
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                bail!("no Codex CLI login found at {}; run `codex login` first or use Sign in (Codex OAuth) instead", path.display())
            }
            Err(e) => return Err(e.into()),
        };
        if meta.file_type().is_symlink() {
            bail!("refusing symlink Codex auth file: {}", path.display());
        }
        if !meta.is_file() || meta.len() > 1 << 20 {
            bail!("unexpected Codex auth file at {}", path.display());
        }
        let doc: Value = serde_json::from_slice(&std::fs::read(&path)?).map_err(|e| anyhow!("parse Codex auth file: {e}"))?;
        let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let tokens = doc.get("tokens").cloned().unwrap_or(Value::Null);
        let pick = |k: &str| first_non_empty(&[&s(&tokens, k), &s(&doc, k)]).to_string();
        let (access_token, refresh_token, id_token, mut account_id) = (pick("access_token"), pick("refresh_token"), pick("id_token"), pick("account_id"));
        if access_token.trim().is_empty() {
            if !s(&doc, "OPENAI_API_KEY").trim().is_empty() {
                bail!(
                    "found API key mode in ~/.codex/auth.json (no ChatGPT OAuth tokens); click Sign in (Codex OAuth) instead, or add the key via `liftgate add-provider --preset openai-responses --api-key-env OPENAI_API_KEY --sync`"
                );
            }
            bail!("no ChatGPT OAuth access token in Codex auth file; run `codex login` first or use Sign in (Codex OAuth)");
        }
        let c = extract_openai_jwt_claims(&access_token);
        let ic = extract_openai_jwt_claims(&id_token);
        let subject = first_non_empty(&[&c.subject, &ic.subject]).to_string();
        let email = first_non_empty(&[&c.email, &ic.email]).to_string();
        let name = first_non_empty(&[&c.name, &ic.name]).to_string();
        account_id = first_non_empty(&[&account_id, &c.chatgpt_account_id, &ic.chatgpt_account_id]).to_string();
        let plan = first_non_empty(&[&c.plan_type, &ic.plan_type]).to_string();
        // Never store the raw token as the subject; hash a stable identity for the ID.
        let hash_key = first_non_empty(&[&subject, &account_id, &email, &access_token]).to_string();
        let expires_at = if c.exp_unix > 0 {
            c.exp_unix * 1000
        } else if ic.exp_unix > 0 {
            ic.exp_unix * 1000
        } else {
            self.now_ms() + 55 * 60 * 1000
        };
        let acc = Account {
            id: format!("chatgpt-codex-{}", &subject_hash(&hash_key)[..10]),
            email,
            name,
            subject,
            client_id: CODEX_OAUTH_CLIENT_ID.into(),
            auth_mode: AUTH_MODE_CODEX.into(),
            chatgpt_account_id: account_id,
            plan_type: plan,
            status: "connected".into(),
            scopes: ["openid", "profile", "email", "offline_access"].map(String::from).to_vec(),
            sharing_enabled: true,
            access_token,
            refresh_token,
            expires_at,
            updated_at: Some((self.now)()),
            ..Default::default()
        };
        self.upsert_account(acc)
    }

    /// Lists the models one account can use on its backend (Codex:
    /// chatgpt.com/backend-api/codex/models; SIWC: resource /models),
    /// retrying once through a forced refresh on 401.
    pub async fn fetch_models(&self, account_id: &str) -> Result<(Vec<ChatGPTModelInfo>, AccountSummary)> {
        let mut ti = if account_id.is_empty() { self.select_pool_candidate("", "", &Default::default()).await? } else { self.token_for_account(account_id).await? };
        let is_codex = ti.auth_mode == AUTH_MODE_CODEX;
        let endpoint =
            if is_codex { format!("{}/models?client_version={CODEX_CLI_VERSION}", self.codex_base_url.trim_end_matches('/')) } else { format!("{}/models", self.resource_url.trim_end_matches('/')) };
        let fetch = |ti: TokenInfo| {
            let endpoint = endpoint.clone();
            async move {
                let mut rb = self.http.get(&endpoint).bearer_auth(&ti.access_token).header("accept", "application/json");
                if is_codex {
                    rb = apply_codex_headers(rb, &ti.chatgpt_account_id, "");
                }
                let resp = rb.send().await.map_err(|e| anyhow!("fetch ChatGPT models: {e}"))?;
                let status = resp.status().as_u16();
                let mut body = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
                body.truncate(2 << 20);
                anyhow::Ok((status, body))
            }
        };
        let (mut status, mut body) = fetch(ti.clone()).await?;
        if status == 401 {
            ti = self.refresh_token_for_account(&ti.account.id, &ti.access_token).await?;
            (status, body) = fetch(ti.clone()).await?;
        }
        if status >= 400 {
            return Err(format_siwc_error(status, &body));
        }
        Ok((parse_chatgpt_models(&body)?, ti.account))
    }
}
