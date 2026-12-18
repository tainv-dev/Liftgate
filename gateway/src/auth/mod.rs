//! ChatGPT account management: Codex CLI OAuth / SIWC sign-in, 0600 account
//! vault, token refresh, multi-account pool and live quota.

pub mod codex;
mod oauth;
pub mod pool;
pub mod usage;
pub mod wake;

pub use codex::*;
pub use pool::*;
pub use usage::*;
pub use wake::*;

use crate::fsutil;
use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const DEFAULT_SIWC_ISSUER: &str = "https://auth.openai.com";
pub const DEFAULT_SIWC_RESOURCE_URL: &str = "https://api.openai.com/v1";
pub const SIWC_SHARING_SCOPE: &str = "chatgpt.tokens.use.direct";
const CLOCK_SKEW_SECS: i64 = 5 * 60;
const REFRESH_WINDOW_MS: i64 = 5 * 60 * 1000;

const GRANT_ERRORS: &[&str] = &["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_reused", "refresh_token_invalidated"];

fn mapped_error_message(code: &str) -> Option<&'static str> {
    Some(match code {
        "subscription_sharing_usage_limit_exceeded" => "ChatGPT subscription sharing limit reached; it does not fall back to API billing.",
        "subscription_sharing_user_not_eligible" => "This ChatGPT account or workspace is not eligible for subscription sharing.",
        "subscription_sharing_unsupported_capability" => "This request uses a capability not supported by ChatGPT subscription sharing.",
        "subscription_sharing_route_not_supported" => "This endpoint does not support ChatGPT subscription sharing.",
        "subscription_sharing_invalid_user" => "Unable to verify ChatGPT subscription; please sign in again.",
        "subscription_sharing_usage_unavailable" => "ChatGPT subscription usage service is temporarily unavailable.",
        "subscription_sharing_user_unavailable" => "ChatGPT account is temporarily unavailable.",
        "chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context" => "Please re-authorize and allow subscription sharing.",
        "access_denied" => "ChatGPT authorization was cancelled or denied.",
        "model_not_found" => "This model is unavailable on your ChatGPT plan.",
        _ => return None,
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub subject: String,
    pub client_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host_id: String,
    /// codex | siwc (empty = legacy siwc)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub auth_mode: String,
    #[serde(rename = "chatgptAccountId", skip_serializing_if = "String::is_empty")]
    pub chatgpt_account_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_type: String,
    /// connected | reauth_required | disconnected
    pub status: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    pub sharing_enabled: bool,
    pub active: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub priority: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub access_token: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub refresh_token: String,
    /// unix ms
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub expires_at: i64,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub earliest_refresh_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

pub(crate) fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// Public, secret-free view returned by API/CLI/UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountSummary {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub auth_mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_type: String,
    pub status: String,
    pub sharing_enabled: bool,
    pub active: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub priority: i64,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub cooldown_until: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cooldown_reason: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub last_error_code: i64,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub request_count: i64,
    /// unix ms of the last wake-up request (this gateway run).
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub last_wake_at: i64,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub expires_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AccountStoreFile {
    pub version: i64,
    pub accounts: Vec<Account>,
    pub pool: PoolConfig,
}

/// Everything a caller needs to reach the right backend for one account.
#[derive(Debug, Clone, Default)]
pub struct TokenInfo {
    pub access_token: String,
    pub chatgpt_account_id: String,
    /// codex | siwc
    pub auth_mode: String,
    pub account: AccountSummary,
}

/// Pollable state of the (at most one) sign-in flow:
/// idle, starting, pending, cancelling, success, error, cancelled.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStatus {
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub login_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

/// OAuth/backend error with the provider's error code kept for callers.
#[derive(Debug, Clone)]
pub struct SiwcError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for SiwcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for SiwcError {}

pub type BrowserOpener = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;

/// Cancellation flag shared between a sign-in flow and its controller.
#[derive(Clone)]
pub(crate) struct CancelToken(Arc<tokio::sync::watch::Sender<bool>>);

impl CancelToken {
    fn new() -> Self {
        Self(Arc::new(tokio::sync::watch::channel(false).0))
    }
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }
    pub async fn cancelled(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }
}

#[derive(Default)]
struct LoginState {
    cancel: Option<CancelToken>,
    status: SignInStatus,
}

/// Handles ChatGPT PKCE OAuth, JWKS verification, refresh and 0600
/// multi-account persistence. Construct, adjust endpoints, then wrap in Arc.
pub struct SiwcManager {
    store_mu: Mutex<()>,
    path: PathBuf,
    pub(crate) issuer: String,
    pub(crate) resource_url: String,
    pub(crate) codex_base_url: String,
    pub(crate) codex_usage_url: String,
    pub(crate) codex_callback_addr: String,
    pub(crate) send_host_id: bool,
    pub(crate) http: reqwest::Client,
    pub(crate) now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    refresh_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub(crate) pool_state: Mutex<HashMap<String, pool::AccountPoolState>>,
    pub(crate) usage_cache: Mutex<HashMap<String, (ChatGPTAccountUsage, DateTime<Utc>)>>,
    pub(crate) metadata: Mutex<Option<oauth::OidcMetadata>>,
    pub(crate) jwks: Mutex<Option<oauth::JwksDoc>>,
    pub(crate) browser_opener: Option<BrowserOpener>,
    login: Mutex<LoginState>,
}

pub fn default_chatgpt_accounts_path(config_dir: &Path) -> PathBuf {
    config_dir.join("chatgpt-accounts.json")
}

pub(crate) fn default_http_client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http client")
}

pub(crate) fn first_non_empty<'a>(vals: &[&'a str]) -> &'a str {
    vals.iter().copied().find(|v| !v.is_empty()).unwrap_or("")
}

/// Legacy rows (no mode) are SIWC; unknown values also map to SIWC.
pub fn normalize_auth_mode(mode: &str) -> &'static str {
    if mode.trim().eq_ignore_ascii_case(AUTH_MODE_CODEX) { AUTH_MODE_CODEX } else { AUTH_MODE_SIWC }
}

/// New sign-ins default to codex (works on Free/Plus/Pro).
pub fn normalize_sign_in_mode(mode: &str) -> &'static str {
    if mode.trim().eq_ignore_ascii_case(AUTH_MODE_SIWC) { AUTH_MODE_SIWC } else { AUTH_MODE_CODEX }
}

fn summarize(a: &Account) -> AccountSummary {
    AccountSummary {
        id: a.id.clone(),
        email: a.email.clone(),
        name: a.name.clone(),
        auth_mode: normalize_auth_mode(&a.auth_mode).into(),
        plan_type: a.plan_type.clone(),
        status: a.status.clone(),
        sharing_enabled: a.sharing_enabled,
        active: a.active,
        disabled: a.disabled,
        priority: a.priority,
        expires_at: a.expires_at,
        updated_at: a.updated_at,
        ..Default::default()
    }
}

fn not_found(id: &str) -> anyhow::Error {
    anyhow!("ChatGPT account {id:?} not found")
}

const NO_ACCOUNT: &str = "no connected ChatGPT account found; sign in from Liftgate Studio or `liftgate chatgpt login`";

impl SiwcManager {
    pub fn new(storage_path: PathBuf) -> Self {
        Self {
            store_mu: Mutex::new(()),
            path: storage_path,
            issuer: DEFAULT_SIWC_ISSUER.into(),
            resource_url: DEFAULT_SIWC_RESOURCE_URL.into(),
            codex_base_url: DEFAULT_CODEX_BASE_URL.into(),
            codex_usage_url: String::new(),
            codex_callback_addr: CODEX_CALLBACK_ADDR.into(),
            send_host_id: false,
            http: default_http_client(),
            now: Arc::new(Utc::now),
            refresh_locks: Mutex::new(HashMap::new()),
            pool_state: Mutex::new(HashMap::new()),
            usage_cache: Mutex::new(HashMap::new()),
            metadata: Mutex::new(None),
            jwks: Mutex::new(None),
            browser_opener: None,
            login: Mutex::new(LoginState::default()),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn resource_url(&self) -> &str {
        &self.resource_url
    }
    pub fn codex_base_url(&self) -> &str {
        &self.codex_base_url
    }
    pub fn codex_responses_url(&self) -> String {
        format!("{}/responses", self.codex_base_url.trim_end_matches('/'))
    }
    pub(crate) fn now_ms(&self) -> i64 {
        (self.now)().timestamp_millis()
    }

    // ---------- persistence ----------

    pub(crate) fn read_store(&self) -> Result<AccountStoreFile> {
        let _g = self.store_mu.lock();
        self.read_store_locked()
    }

    fn read_store_locked(&self) -> Result<AccountStoreFile> {
        let meta = match std::fs::symlink_metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(AccountStoreFile { version: 1, ..Default::default() }),
            Err(e) => return Err(e.into()),
        };
        if meta.file_type().is_symlink() {
            bail!("refusing symlink ChatGPT accounts store: {}", self.path.display());
        }
        let raw = std::fs::read(&self.path)?;
        crate::jsonutil::from_slice_lenient(&raw).map_err(|e| anyhow!("parse ChatGPT accounts store: {e}"))
    }

    fn write_store_locked(&self, doc: &AccountStoreFile) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            fsutil::ensure_safe_dir(dir)?;
        }
        fsutil::reject_symlink(&self.path)?;
        let mut data = serde_json::to_vec_pretty(doc)?;
        data.push(b'\n');
        fsutil::write_atomic(&self.path, &data, ".chatgpt-")?;
        Ok(())
    }

    /// Persists accounts while keeping the stored pool config.
    fn write_accounts_locked(&self, accounts: Vec<Account>) -> Result<()> {
        let mut doc = self.read_store_locked()?;
        doc.version = 1;
        doc.accounts = accounts;
        self.write_store_locked(&doc)
    }

    /// Runs `f` on the account list under the store lock and persists it.
    pub(crate) fn mutate_accounts<T>(&self, f: impl FnOnce(&mut Vec<Account>) -> Result<T>) -> Result<(T, Vec<Account>)> {
        let _g = self.store_mu.lock();
        let mut accounts = self.read_store_locked()?.accounts;
        let out = f(&mut accounts)?;
        self.write_accounts_locked(accounts.clone())?;
        Ok((out, accounts))
    }

    pub(crate) fn mutate_store<T>(&self, f: impl FnOnce(&mut AccountStoreFile) -> Result<T>) -> Result<T> {
        let _g = self.store_mu.lock();
        let mut doc = self.read_store_locked()?;
        let out = f(&mut doc)?;
        doc.version = 1;
        self.write_store_locked(&doc)?;
        Ok(out)
    }

    fn summaries(&self, accounts: &[Account]) -> Vec<AccountSummary> {
        accounts.iter().map(|a| self.summarize_with_pool(a)).collect()
    }

    // ---------- account ops ----------

    pub fn list(&self) -> Result<Vec<AccountSummary>> {
        Ok(self.summaries(&self.read_store()?.accounts))
    }

    pub fn activate(&self, id: &str) -> Result<Vec<AccountSummary>> {
        let (_, accounts) = self.mutate_accounts(|accs| {
            if !accs.iter().any(|a| a.id == id) {
                return Err(not_found(id));
            }
            for a in accs.iter_mut() {
                a.active = a.id == id;
            }
            Ok(())
        })?;
        Ok(self.summaries(&accounts))
    }

    pub async fn remove(&self, id: &str) -> Result<Vec<AccountSummary>> {
        let (target, kept) = self.mutate_accounts(|accs| {
            let pos = accs.iter().position(|a| a.id == id).ok_or_else(|| not_found(id))?;
            let target = accs.remove(pos);
            if target.active
                && let Some(first) = accs.first_mut()
            {
                first.active = true;
            }
            Ok(target)
        })?;
        self.pool_state.lock().remove(id);
        if !target.refresh_token.is_empty() && !target.client_id.is_empty() {
            let _ = self.revoke_best_effort(&target.client_id, &target.refresh_token).await;
        }
        Ok(self.summaries(&kept))
    }

    /// Inserts or updates (by subject or id) an account row, preserving the
    /// existing row's active/disabled/priority flags.
    pub(crate) fn upsert_account(&self, mut acc: Account) -> Result<AccountSummary> {
        let ((), _) = self.mutate_accounts(|accs| {
            let has_active = accs.iter().any(|a| a.active);
            let max_priority = accs.iter().map(|a| a.priority).max().unwrap_or(0);
            let mut updated = false;
            for a in accs.iter_mut() {
                if (!acc.subject.is_empty() && a.subject == acc.subject) || a.id == acc.id {
                    acc.id = a.id.clone();
                    acc.active = a.active;
                    acc.disabled = a.disabled;
                    acc.priority = a.priority;
                    *a = acc.clone();
                    updated = true;
                }
            }
            if !updated {
                acc.active = !has_active;
                acc.priority = max_priority + 1;
                accs.push(acc.clone());
            }
            Ok(())
        })?;
        Ok(self.summarize_with_pool(&acc))
    }

    // ---------- tokens ----------

    fn token_info(&self, acc: &Account) -> TokenInfo {
        TokenInfo {
            access_token: acc.access_token.clone(),
            chatgpt_account_id: acc.chatgpt_account_id.clone(),
            auth_mode: normalize_auth_mode(&acc.auth_mode).into(),
            account: self.summarize_with_pool(acc),
        }
    }

    fn refresh_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = if id.is_empty() { "__default__" } else { id };
        self.refresh_locks.lock().entry(key.to_string()).or_default().clone()
    }

    /// Valid access token plus routing metadata for `account_id` (or the
    /// active account when empty), refreshing near expiry.
    pub async fn token_for_account(&self, account_id: &str) -> Result<TokenInfo> {
        self.token_for_account_inner(account_id, false, "").await.map_err(|(_, e)| e)
    }

    /// Forces a refresh (after an upstream 401) unless a concurrent caller
    /// already rotated the token away from `stale_token`.
    pub async fn refresh_token_for_account(&self, account_id: &str, stale_token: &str) -> Result<TokenInfo> {
        self.token_for_account_inner(account_id, true, stale_token).await.map_err(|(_, e)| e)
    }

    /// Like token_for_account but also returns the account summary on error.
    #[allow(clippy::result_large_err, reason = "internal, short-lived; callers destructure it immediately")]
    pub(crate) async fn token_for_account_inner(&self, account_id: &str, force: bool, stale: &str) -> std::result::Result<TokenInfo, (Option<TokenInfo>, anyhow::Error)> {
        let accounts = self.read_store().map_err(|e| (None, e))?.accounts;
        let pick = |pred: &dyn Fn(&Account) -> bool| accounts.iter().position(pred);
        let idx = if !account_id.is_empty() {
            pick(&|a| a.id == account_id)
        } else {
            pick(&|a| a.active && !a.disabled).or_else(|| pick(&|a| !a.disabled)).or_else(|| pick(&|a| a.active)).or(if accounts.is_empty() { None } else { Some(0) })
        };
        let Some(idx) = idx else {
            return Err((None, if account_id.is_empty() { anyhow!(NO_ACCOUNT) } else { not_found(account_id) }));
        };
        let target_id = accounts[idx].id.clone();

        let lock = self.refresh_lock(&target_id);
        let _guard = lock.lock().await;

        // Re-read under the refresh lock: flags may have changed meanwhile.
        let accounts = self.read_store().map_err(|e| (None, e))?.accounts;
        let Some(mut acc) = accounts.into_iter().find(|a| a.id == target_id) else {
            return Err((None, not_found(&target_id)));
        };
        if acc.status == "reauth_required" || acc.access_token.is_empty() {
            return Err((Some(self.token_info(&acc)), anyhow!("ChatGPT session requires re-authentication")));
        }
        let is_codex = normalize_auth_mode(&acc.auth_mode) == AUTH_MODE_CODEX;
        let now_ms = self.now_ms();
        // Refreshing before earliest_refresh_at can flag the refresh token as
        // reused; keep serving the cached token while it is still valid.
        if acc.earliest_refresh_at > now_ms && acc.expires_at > now_ms {
            return Ok(self.token_info(&acc));
        }
        if force {
            if !stale.is_empty() && acc.access_token != stale && acc.expires_at > now_ms + REFRESH_WINDOW_MS {
                return Ok(self.token_info(&acc));
            }
        } else if acc.expires_at > now_ms + REFRESH_WINDOW_MS {
            return Ok(self.token_info(&acc));
        }
        if acc.refresh_token.is_empty() {
            if acc.expires_at > now_ms {
                return Ok(self.token_info(&acc));
            }
            return Err((Some(self.token_info(&acc)), anyhow!("ChatGPT access token expired and no refresh token is available")));
        }

        let mut form = vec![("grant_type", "refresh_token".to_string()), ("client_id", acc.client_id.clone()), ("refresh_token", acc.refresh_token.clone())];
        if !is_codex {
            form.push(("resource", self.resource_url.clone()));
        }
        let tok = match self.exchange_tokens(&form).await {
            Ok(t) => t,
            Err(e) => {
                if let Some(se) = e.downcast_ref::<SiwcError>()
                    && GRANT_ERRORS.contains(&se.code.as_str())
                {
                    acc.status = "reauth_required".into();
                    acc.access_token.clear();
                    acc.refresh_token.clear();
                    acc.scopes.clear();
                    acc.sharing_enabled = false;
                    let copy = acc.clone();
                    let _ = self.mutate_accounts(|accs| {
                        if let Some(a) = accs.iter_mut().find(|a| a.id == copy.id) {
                            let active = a.active;
                            *a = copy;
                            a.active = active;
                        }
                        Ok(())
                    });
                }
                return Err((Some(self.token_info(&acc)), e));
            }
        };

        if !tok.id_token.is_empty() {
            match self.verify_id_token(&tok.id_token, &acc.client_id, "", (self.now)()).await {
                Ok(c) => {
                    if !acc.subject.is_empty() && acc.subject != c.subject {
                        return Err((Some(self.token_info(&acc)), anyhow!("refreshed ChatGPT token subject mismatch")));
                    }
                    if !c.email.is_empty() {
                        acc.email = c.email;
                    }
                    if !c.name.is_empty() {
                        acc.name = c.name;
                    }
                }
                Err(e) => return Err((Some(self.token_info(&acc)), e)),
            }
        }
        if !tok.scope.is_empty() {
            acc.scopes = tok.scope.split_whitespace().map(String::from).collect();
            if !is_codex {
                acc.sharing_enabled = acc.scopes.iter().any(|s| s == SIWC_SHARING_SCOPE);
            }
        }
        acc.access_token = tok.access_token.clone();
        if !tok.refresh_token.is_empty() {
            acc.refresh_token = tok.refresh_token.clone();
        }
        let mut expires_in = tok.expires_in;
        if is_codex {
            let c = extract_openai_jwt_claims(&tok.access_token);
            let ic = extract_openai_jwt_claims(&tok.id_token);
            let id = first_non_empty(&[&c.chatgpt_account_id, &ic.chatgpt_account_id]);
            if !id.is_empty() {
                acc.chatgpt_account_id = id.into();
            }
            let plan = first_non_empty(&[&c.plan_type, &ic.plan_type]);
            if !plan.is_empty() {
                acc.plan_type = plan.into();
            }
            if expires_in <= 0 {
                let exp = if c.exp_unix != 0 { c.exp_unix } else { ic.exp_unix };
                let now_s = (self.now)().timestamp();
                expires_in = if exp > now_s { exp - now_s } else { 3600 };
            }
        }
        acc.expires_at = self.now_ms() + expires_in * 1000;
        acc.earliest_refresh_at = tok.earliest_refresh_at;
        acc.status = "connected".into();
        acc.updated_at = Some((self.now)());

        let copy = acc.clone();
        let res = self.mutate_accounts(|accs| {
            if let Some(a) = accs.iter_mut().find(|a| a.id == copy.id) {
                let active = a.active;
                *a = copy;
                a.active = active;
            }
            Ok(())
        });
        if let Err(e) = res {
            return Err((Some(self.token_info(&acc)), e));
        }
        if let Some(a) = self.read_store().ok().and_then(|d| d.accounts.into_iter().find(|a| a.id == acc.id)) {
            acc.active = a.active;
        }
        Ok(self.token_info(&acc))
    }

    // ---------- sign-in state ----------

    pub fn sign_in_status(&self) -> SignInStatus {
        let mut st = self.login.lock().status.clone();
        if st.status.is_empty() {
            st.status = "idle".into();
        }
        st
    }

    pub fn cancel_sign_in(&self) -> bool {
        let mut l = self.login.lock();
        let Some(tok) = l.cancel.clone() else { return false };
        if l.status.status == "starting" || l.status.status == "pending" {
            l.status.status = "cancelling".into();
            l.status.updated_at = Some((self.now)());
        }
        drop(l);
        tok.cancel();
        true
    }

    fn reserve_sign_in(&self, starting: bool) -> Result<CancelToken> {
        let mut l = self.login.lock();
        if l.cancel.is_some() {
            bail!("a ChatGPT sign-in flow is already in progress");
        }
        let tok = CancelToken::new();
        l.cancel = Some(tok.clone());
        if starting {
            let now = (self.now)();
            l.status = SignInStatus { status: "starting".into(), started_at: Some(now), updated_at: Some(now), ..Default::default() };
        }
        Ok(tok)
    }

    fn release_sign_in(&self) {
        self.login.lock().cancel = None;
    }

    /// Starts the PKCE flow in the background and returns at once with
    /// status "starting"; poll sign_in_status for the URL and the outcome.
    /// The flow belongs to the manager, so it survives client disconnects.
    pub fn begin_sign_in(self: &Arc<Self>, existing_id: &str, reconsent: bool, mode: &str, opener: Option<BrowserOpener>) -> Result<SignInStatus> {
        let mode = normalize_sign_in_mode(mode);
        let tok = self.reserve_sign_in(true)?;
        let this = self.clone();
        let existing_id = existing_id.to_string();
        tokio::spawn(async move {
            let t2 = this.clone();
            let on_url = move |url: &str| {
                let mut l = t2.login.lock();
                l.status.status = "pending".into();
                l.status.login_url = url.to_string();
                l.status.updated_at = Some((t2.now)());
            };
            let res = tokio::time::timeout(Duration::from_secs(600), this.run_sign_in(&tok, &existing_id, reconsent, mode, opener, &on_url)).await;
            let timed_out = res.is_err();
            let res = res.unwrap_or_else(|_| Err(anyhow!("ChatGPT sign-in timed out")));
            let mut l = this.login.lock();
            l.status.login_url.clear();
            l.status.updated_at = Some((this.now)());
            match res {
                Ok(acc) => {
                    l.status.status = "success".into();
                    l.status.error.clear();
                    l.status.account = Some(acc);
                }
                Err(_) if l.status.status == "cancelling" => {
                    l.status.status = "cancelled".into();
                    l.status.error = "ChatGPT sign-in was cancelled".into();
                }
                Err(_) if timed_out => {
                    l.status.status = "cancelled".into();
                    l.status.error = "ChatGPT sign-in was cancelled or timed out".into();
                }
                Err(e) => {
                    l.status.status = "error".into();
                    l.status.error = e.to_string();
                }
            }
            l.cancel = None;
        });
        Ok(self.sign_in_status())
    }

    /// Runs the whole browser flow in the foreground (CLI).
    pub async fn start_sign_in(&self, existing_id: &str, reconsent: bool, mode: &str, opener: Option<BrowserOpener>, on_url: &(dyn Fn(&str) + Send + Sync)) -> Result<AccountSummary> {
        let mode = normalize_sign_in_mode(mode);
        let tok = self.reserve_sign_in(false)?;
        let res = tokio::time::timeout(Duration::from_secs(600), self.run_sign_in(&tok, existing_id, reconsent, mode, opener, on_url)).await;
        self.release_sign_in();
        res.unwrap_or_else(|_| Err(anyhow!("ChatGPT sign-in timed out")))
    }

    #[cfg(test)]
    pub(crate) fn sign_in_in_progress(&self) -> bool {
        self.login.lock().cancel.is_some()
    }
}

/// Opens a URL in the system browser.
pub fn open_external_url(raw: &str) -> Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(raw);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", raw]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(raw);
        c
    };
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// ---------- error formatting ----------

fn extract_siwc_code(v: &serde_json::Value) -> String {
    let mut cur = v;
    for _ in 0..4 {
        let Some(m) = cur.as_object() else { break };
        if let Some(n) = m.get("error") {
            cur = n;
            continue;
        }
        if let Some(n) = m.get("detail") {
            cur = n;
            continue;
        }
        if let Some(c) = m.get("code").and_then(|c| c.as_str()) {
            return c.to_string();
        }
        break;
    }
    cur.as_str().unwrap_or("").to_string()
}

fn extract_oauth_description(v: &serde_json::Value) -> String {
    let mut cur = v;
    for _ in 0..4 {
        let Some(m) = cur.as_object() else { break };
        if let Some(d) = m.get("error_description").and_then(|d| d.as_str())
            && !d.trim().is_empty()
        {
            return d.to_string();
        }
        if let Some(n) = m.get("error") {
            if n.as_str().is_some_and(|s| !s.is_empty()) {
                return String::new();
            }
            cur = n;
            continue;
        }
        if let Some(n) = m.get("detail") {
            cur = n;
            continue;
        }
        break;
    }
    String::new()
}

/// Strips control characters and caps length (no terminal escapes / log floods).
pub fn sanitize_oauth_description(s: &str) -> String {
    let cleaned: String = s.trim().chars().filter(|&c| !(c < '\u{20}' || c == '\u{7f}')).collect();
    crate::protocol::truncate(&cleaned, 180).to_string()
}

fn parse_body(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).unwrap_or(serde_json::Value::Null)
}

pub fn format_siwc_error(status: u16, body: &[u8]) -> anyhow::Error {
    let parsed = parse_body(body);
    let code = extract_siwc_code(&parsed).replacen("subscription_sharing_v2_", "subscription_sharing_", 1);
    let desc = sanitize_oauth_description(&extract_oauth_description(&parsed));
    let message = if GRANT_ERRORS.contains(&code.as_str()) {
        let mut m = "ChatGPT session expired or revoked; please sign in again.".to_string();
        if !desc.is_empty() {
            m += &format!(" ({desc})");
        }
        m
    } else if let Some(m) = mapped_error_message(&code) {
        format!("{m} ({code})")
    } else {
        let mut m = if code.is_empty() { format!("ChatGPT request failed (HTTP {status})") } else { format!("ChatGPT request failed (HTTP {status}, {code})") };
        if !desc.is_empty() {
            m += &format!(": {desc}");
        }
        m
    };
    SiwcError { code, message }.into()
}

/// Error returned on the OAuth redirect itself (before token exchange).
pub fn format_callback_error(code: &str, description: &str) -> anyhow::Error {
    let code = code.trim().to_string();
    if let Some(m) = mapped_error_message(&code) {
        return SiwcError { message: format!("{m} ({code})"), code }.into();
    }
    let mut msg = "ChatGPT authorization callback returned error".to_string();
    if !code.is_empty() {
        msg += &format!(" ({code})");
    }
    let desc = sanitize_oauth_description(description);
    if !desc.is_empty() {
        msg += &format!(": {desc}");
    }
    msg += "; please try signing in again.";
    SiwcError { code, message: msg }.into()
}

/// Failed code→token or refresh exchange, with the real status and code.
pub fn format_token_exchange_error(status: u16, body: &[u8]) -> anyhow::Error {
    let parsed = parse_body(body);
    let code = extract_siwc_code(&parsed);
    let desc = sanitize_oauth_description(&extract_oauth_description(&parsed));
    if let Some(m) = mapped_error_message(&code) {
        return SiwcError { message: format!("{m} ({code})"), code }.into();
    }
    let mut msg = format!("ChatGPT token exchange rejected (HTTP {status}");
    if !code.is_empty() {
        msg += &format!(", {code}");
    }
    msg += ")";
    if !desc.is_empty() {
        msg += &format!(": {desc}");
    }
    msg += "; please try signing in again.";
    SiwcError { code, message: msg }.into()
}

#[cfg(test)]
mod tests;
