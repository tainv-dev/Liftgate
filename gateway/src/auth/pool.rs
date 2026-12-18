//! Multi-account pool: fill-first drains accounts in priority order;
//! round-robin spreads load with a sticky window (better cache reuse).

use super::*;
use std::collections::HashSet;

pub const POOL_STRATEGY_FILL_FIRST: &str = "fill-first";
pub const POOL_STRATEGY_ROUND_ROBIN: &str = "round-robin";
pub const DEFAULT_STICKY_LIMIT: i64 = 3;
/// Account-wide lock key (vs per-model locks).
pub const POOL_LOCK_ALL: &str = "__all";

pub const MAX_RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(30 * 60);
pub const TRANSIENT_COOLDOWN: Duration = Duration::from_secs(30);
pub const AUTH_FAILURE_COOLDOWN: Duration = Duration::from_secs(2 * 60);
pub const MODEL_UNSUPPORTED_LOCK: Duration = Duration::from_secs(30 * 60);
pub const BACKOFF_BASE: Duration = Duration::from_secs(2);
pub const BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);
pub const BACKOFF_MAX_LEVEL: u32 = 15;

/// Persisted in the accounts store under "pool".
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PoolConfig {
    /// fill-first (default) | round-robin
    pub strategy: String,
    /// consecutive uses per account in round-robin
    pub sticky_limit: i64,
    /// Start idle 5-hour windows with a tiny request (see wake.rs).
    pub wake_up: bool,
    /// Model for wake-up requests; empty picks the smallest automatically.
    pub wake_model: String,
}

/// Partial update from the API: omitted fields keep their stored value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PoolConfigPatch {
    pub strategy: Option<String>,
    pub sticky_limit: Option<i64>,
    pub wake_up: Option<bool>,
    pub wake_model: Option<String>,
}

pub fn normalize_pool_config(mut cfg: PoolConfig) -> PoolConfig {
    cfg.strategy = if cfg.strategy.trim() == POOL_STRATEGY_ROUND_ROBIN { POOL_STRATEGY_ROUND_ROBIN } else { POOL_STRATEGY_FILL_FIRST }.into();
    if cfg.sticky_limit <= 0 {
        cfg.sticky_limit = DEFAULT_STICKY_LIMIT;
    }
    cfg.sticky_limit = cfg.sticky_limit.min(50);
    cfg
}

/// Every usable account is cooling down; the proxy turns this into 429.
#[derive(Debug, Clone)]
pub struct PoolExhaustedError {
    pub total: usize,
    /// unix ms
    pub earliest_reset_at: i64,
    pub last_error: String,
}

impl std::fmt::Display for PoolExhaustedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "all {} ChatGPT account(s) are temporarily unavailable", self.total)?;
        if self.earliest_reset_at > 0 {
            write!(f, "; earliest reset in {}", format_reset_duration(self.earliest_reset_at - Utc::now().timestamp_millis()))?;
        }
        if !self.last_error.is_empty() {
            write!(f, " ({})", self.last_error)?;
        }
        Ok(())
    }
}
impl std::error::Error for PoolExhaustedError {}

/// Token fetch failure for one specific account (so selection can rotate).
#[derive(Debug)]
struct TokenAttemptError {
    account_id: String,
    err: anyhow::Error,
}

/// Renders a millisecond duration as "Xm Ys" / "Ys".
pub fn format_reset_duration(ms: i64) -> String {
    let sec = (ms.max(0) + 999) / 1000;
    if sec >= 60 { format!("{}m {}s", sec / 60, sec % 60) } else { format!("{sec}s") }
}

/// In-memory only: cooldowns reset on restart (a natural "try again").
#[derive(Debug, Clone, Default)]
pub(crate) struct AccountPoolState {
    pub model_locks: HashMap<String, i64>,
    pub backoff_level: u32,
    pub last_error: String,
    pub last_error_code: i64,
    pub last_error_at: i64,
    pub last_used_at: i64,
    /// Monotonic tie-breaker for picks within the same millisecond.
    pub last_used_order: u64,
    pub consecutive_use_count: i64,
    pub request_count: i64,
    pub error_count: i64,
    /// unix ms of the last successful wake-up request.
    pub last_wake_at: i64,
    /// unix ms before which the wake-up check skips this account.
    pub wake_after: i64,
}

impl AccountPoolState {
    fn prune(&mut self, now_ms: i64) {
        self.model_locks.retain(|_, until| *until > now_ms);
    }
    /// Active lock expiry for a model (model or account-wide), 0 when usable.
    fn lock_until(&self, model: &str, now_ms: i64) -> i64 {
        [model, POOL_LOCK_ALL].iter().filter_map(|k| self.model_locks.get(*k)).copied().filter(|v| *v > now_ms).max().unwrap_or(0)
    }
}

/// Explicit positive priority first, then store order for legacy rows.
fn effective_priority(a: &Account, idx: usize) -> i64 {
    if a.priority > 0 { a.priority } else { 1000 + idx as i64 }
}

/// Maps an upstream failure to a cooldown policy: text rules first, then
/// HTTP status. Returns (cooldown, model_scoped, should_failover, reason);
/// should_failover=false means the request itself is bad (no penalty).
pub fn classify_account_error(status: u16, body: &[u8], retry_after: &str, backoff_level: u32, now: DateTime<Utc>) -> (Duration, bool, bool, String) {
    let mut text = String::from_utf8_lossy(body).to_lowercase();
    let (err_type, err_msg, resets_at, resets_in) = parse_upstream_error(body);
    if !err_type.is_empty() {
        text += &format!(" {}", err_type.to_lowercase());
    }
    if !err_msg.is_empty() {
        text += &format!(" {}", err_msg.to_lowercase());
    }
    let backoff = || {
        let d = BACKOFF_BASE.saturating_mul(1u32 << backoff_level.min(BACKOFF_MAX_LEVEL));
        d.min(BACKOFF_MAX)
    };
    let cap = |d: Duration| d.clamp(BACKOFF_BASE, MAX_RATE_LIMIT_COOLDOWN);
    let has = |needles: &[&str]| needles.iter().any(|n| text.contains(n));

    if has(&["model is not supported", "model_not_found", "model not found", "unsupported model"]) {
        return (MODEL_UNSUPPORTED_LOCK, true, true, "model not supported on this account".into());
    }
    if has(&["usage_limit_reached", "usage limit"]) {
        let secs = if resets_at > 0 { resets_at - now.timestamp() } else { resets_in };
        let d = if secs > 0 { Duration::from_secs(secs as u64) } else { backoff() };
        return (cap(d), false, true, "usage limit reached".into());
    }
    let with_retry_after = || backoff().max(parse_retry_after(retry_after, now));
    if has(&["rate limit", "rate_limit", "quota exceeded", "too many requests", "capacity", "overloaded"]) {
        return (cap(with_retry_after()), false, true, "rate limited".into());
    }
    match status {
        429 => (cap(with_retry_after()), false, true, "rate limited (429)".into()),
        401..=403 => (AUTH_FAILURE_COOLDOWN, false, true, format!("auth/plan failure ({status})")),
        400 | 404 | 405 | 413 | 422 => (Duration::ZERO, false, false, format!("request rejected ({status})")),
        0 | 500.. => (TRANSIENT_COOLDOWN, false, true, format!("transient upstream failure ({status})")),
        _ => (TRANSIENT_COOLDOWN, false, true, format!("upstream failure ({status})")),
    }
}

/// Extracts {"error":{"type","message","resets_at","resets_in_seconds"}}
/// (or the flat shape). Non-JSON bodies return zeros.
pub fn parse_upstream_error(body: &[u8]) -> (String, String, i64, i64) {
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(body) else { return Default::default() };
    let src = if doc.get("error").is_some_and(|e| e.is_object()) { &doc["error"] } else { &doc };
    let s = |k: &str| src.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let n = |k: &str| match src.get(k) {
        Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(0.0) as i64,
        Some(serde_json::Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let t = first_non_empty(&[&s("type"), &s("code")]).to_string();
    (t, s("message"), n("resets_at"), n("resets_in_seconds"))
}

/// Retry-After as delta-seconds or an HTTP-date.
pub fn parse_retry_after(header: &str, now: DateTime<Utc>) -> Duration {
    let h = header.trim();
    if h.is_empty() {
        return Duration::ZERO;
    }
    if let Ok(sec) = h.parse::<i64>() {
        return if sec > 0 { Duration::from_secs(sec as u64) } else { Duration::ZERO };
    }
    if let Ok(t) = DateTime::parse_from_rfc2822(h) {
        let d = t.with_timezone(&Utc) - now;
        if d > chrono::Duration::zero() {
            return d.to_std().unwrap_or_default();
        }
    }
    Duration::ZERO
}

fn sanitize_pool_error(reason: &str, body: &[u8]) -> String {
    let (_, msg, _, _) = parse_upstream_error(body);
    let mut out = reason.to_string();
    let msg = sanitize_oauth_description(&msg);
    if !msg.is_empty() {
        out += &format!(": {msg}");
    }
    crate::protocol::truncate(&out, 200).to_string()
}

impl SiwcManager {
    /// Overlays live pool state onto the persisted summary.
    pub(crate) fn summarize_with_pool(&self, a: &Account) -> AccountSummary {
        let mut s = summarize(a);
        let mut pool = self.pool_state.lock();
        let Some(st) = pool.get_mut(&a.id) else { return s };
        let now = self.now_ms();
        st.prune(now);
        let until = st.model_locks.values().copied().max().unwrap_or(0);
        s.cooldown_until = until;
        if until > now {
            s.cooldown_reason = st.last_error.clone();
            s.last_error_code = st.last_error_code;
        }
        s.request_count = st.request_count;
        s.last_wake_at = st.last_wake_at;
        s
    }

    pub fn pool_config(&self) -> Result<PoolConfig> {
        Ok(normalize_pool_config(self.read_store()?.pool))
    }

    /// Applies a partial update so a client that only knows some fields
    /// cannot reset the others.
    pub fn patch_pool_config(&self, patch: PoolConfigPatch) -> Result<PoolConfig> {
        let mut cfg = self.pool_config()?;
        if let Some(v) = patch.strategy {
            cfg.strategy = v;
        }
        if let Some(v) = patch.sticky_limit {
            cfg.sticky_limit = v;
        }
        if let Some(v) = patch.wake_up {
            cfg.wake_up = v;
        }
        if let Some(v) = patch.wake_model {
            cfg.wake_model = v.trim().to_string();
        }
        self.set_pool_config(cfg)
    }

    pub fn set_pool_config(&self, cfg: PoolConfig) -> Result<PoolConfig> {
        let cfg = normalize_pool_config(cfg);
        let c = cfg.clone();
        self.mutate_store(move |doc| {
            doc.pool = c;
            Ok(())
        })?;
        Ok(cfg)
    }

    /// Enables/disables an account for selection. Disabling the active one
    /// promotes the first enabled account.
    pub fn set_account_enabled(&self, id: &str, enabled: bool) -> Result<Vec<AccountSummary>> {
        let (_, accounts) = self.mutate_accounts(|accs| {
            let a = accs.iter_mut().find(|a| a.id == id).ok_or_else(|| not_found(id))?;
            a.disabled = !enabled;
            if !enabled && !accs.iter().any(|a| a.active && !a.disabled) {
                accs.iter_mut().for_each(|a| a.active = false);
                if let Some(a) = accs.iter_mut().find(|a| !a.disabled) {
                    a.active = true;
                }
            }
            Ok(())
        })?;
        Ok(self.summaries(&accounts))
    }

    /// Assigns priority 1..N following ordered_ids; unlisted accounts keep
    /// their relative order after the listed ones.
    pub fn reorder_accounts(&self, ordered_ids: &[String]) -> Result<Vec<AccountSummary>> {
        let (_, accounts) = self.mutate_accounts(|accs| {
            let mut seen = HashSet::new();
            let mut next = 1;
            for id in ordered_ids {
                if !seen.insert(id.clone()) {
                    continue;
                }
                let a = accs.iter_mut().find(|a| &a.id == id).ok_or_else(|| not_found(id))?;
                a.priority = next;
                next += 1;
            }
            for a in accs.iter_mut().filter(|a| !seen.contains(&a.id)) {
                a.priority = next;
                next += 1;
            }
            accs.sort_by_key(|a| a.priority);
            Ok(())
        })?;
        Ok(self.summaries(&accounts))
    }

    /// Clears cooldown state for one account (or all when id is empty).
    pub fn reset_cooldown(&self, id: &str) -> Result<Vec<AccountSummary>> {
        let accounts = self.read_store()?.accounts;
        if !id.is_empty() && !accounts.iter().any(|a| a.id == id) {
            return Err(not_found(id));
        }
        for (acc_id, st) in self.pool_state.lock().iter_mut() {
            if id.is_empty() || acc_id == id {
                st.model_locks.clear();
                st.backoff_level = 0;
                st.last_error.clear();
                st.last_error_code = 0;
                st.last_error_at = 0;
            }
        }
        Ok(self.summaries(&accounts))
    }

    /// Picks the next usable account for a model and returns its (possibly
    /// refreshed) token. `preferred` pins one account (no rotation);
    /// `exclude` skips accounts already tried for this request.
    pub async fn select_pool_candidate(&self, preferred: &str, model: &str, exclude: &HashSet<String>) -> Result<TokenInfo> {
        let doc = self.read_store()?;
        let cfg = normalize_pool_config(doc.pool);
        let accounts = doc.accounts;
        let now_ms = self.now_ms();

        if !preferred.is_empty() {
            let pinned = accounts.iter().find(|a| a.id == preferred).ok_or_else(|| not_found(preferred))?;
            if pinned.disabled {
                bail!("ChatGPT account {preferred:?} is disabled");
            }
            if exclude.contains(&pinned.id) {
                bail!("ChatGPT account {preferred:?} already failed for this request");
            }
            let (until, last_error) = {
                let mut pool = self.pool_state.lock();
                let st = pool.entry(pinned.id.clone()).or_default();
                st.prune(now_ms);
                (st.lock_until(model, now_ms), st.last_error.clone())
            };
            if until > now_ms {
                return Err(PoolExhaustedError { total: 1, earliest_reset_at: until, last_error }.into());
            }
            return self.token_for_account(&pinned.id).await;
        }

        // Penalize an account whose token fetch fails (e.g. revoked refresh
        // token) and try the next one instead of failing the request.
        let mut tried = HashSet::new();
        loop {
            match self.select_pool_once(&cfg, &accounts, model, exclude, &tried, now_ms).await {
                Err(e) => match e.downcast::<TokenAttemptError>() {
                    Ok(te) => {
                        self.mark_account_failed(&te.account_id, model, 401, &[], "");
                        tried.insert(te.account_id);
                        let _ = te.err;
                    }
                    Err(e) => return Err(e),
                },
                ok => return ok,
            }
        }
    }

    async fn select_pool_once(&self, cfg: &PoolConfig, accounts: &[Account], model: &str, exclude: &HashSet<String>, tried: &HashSet<String>, now_ms: i64) -> Result<TokenInfo> {
        let chosen_id = {
            let mut pool = self.pool_state.lock();
            let mut eligible: Vec<(usize, &Account)> = vec![];
            let (mut total, mut earliest, mut last_err) = (0usize, 0i64, String::new());
            for (i, a) in accounts.iter().enumerate() {
                if a.disabled || a.status == "reauth_required" || a.access_token.is_empty() {
                    continue;
                }
                total += 1;
                let st = pool.entry(a.id.clone()).or_default();
                st.prune(now_ms);
                let until = st.lock_until(model, now_ms);
                if until > now_ms {
                    if earliest == 0 || until < earliest {
                        earliest = until;
                    }
                    if !st.last_error.is_empty() {
                        last_err = st.last_error.clone();
                    }
                    continue;
                }
                if exclude.contains(&a.id) || tried.contains(&a.id) {
                    continue;
                }
                eligible.push((i, a));
            }
            if eligible.is_empty() {
                if earliest > now_ms {
                    return Err(PoolExhaustedError { total, earliest_reset_at: earliest, last_error: last_err }.into());
                }
                bail!(NO_ACCOUNT);
            }

            if cfg.strategy == POOL_STRATEGY_ROUND_ROBIN {
                let use_order = pool.values().map(|s| s.last_used_order).max().unwrap_or(0) + 1;
                let key = |pool: &HashMap<String, AccountPoolState>, id: &str| pool.get(id).map(|s| (s.last_used_at, s.last_used_order)).unwrap_or_default();
                // Sticky window: keep the most-recent account until it was used
                // sticky_limit times in a row, then move to the least-recently-used.
                let most_recent = eligible.iter().copied().max_by_key(|(_, a)| key(&pool, &a.id)).filter(|(_, a)| key(&pool, &a.id) != (0, 0));
                let sticky = most_recent.filter(|(_, a)| {
                    let st = &pool[&a.id];
                    st.consecutive_use_count > 0 && st.consecutive_use_count < cfg.sticky_limit
                });
                if let Some((_, a)) = sticky {
                    let st = pool.get_mut(&a.id).unwrap();
                    st.consecutive_use_count += 1;
                    st.last_used_at = now_ms;
                    st.last_used_order = use_order;
                    a.id.clone()
                } else {
                    let (_, best) = *eligible
                        .iter()
                        .min_by_key(|(i, a)| {
                            let (at, ord) = key(&pool, &a.id);
                            (at, ord, effective_priority(a, *i), !a.active)
                        })
                        .unwrap();
                    let st = pool.get_mut(&best.id).unwrap();
                    st.consecutive_use_count = 1;
                    st.last_used_at = now_ms;
                    st.last_used_order = use_order;
                    best.id.clone()
                }
            } else {
                // fill-first: priority asc, active first, then store order.
                let (_, best) = *eligible.iter().min_by_key(|(i, a)| (effective_priority(a, *i), !a.active, *i)).unwrap();
                pool.get_mut(&best.id).unwrap().last_used_at = now_ms;
                best.id.clone()
            }
        };
        self.token_for_account(&chosen_id).await.map_err(|err| TokenAttemptError { account_id: chosen_id, err }.into())
    }

    /// Records an upstream failure; returns (should_failover, cooldown).
    pub fn mark_account_failed(&self, account_id: &str, model: &str, status: u16, body: &[u8], retry_after: &str) -> (bool, Duration) {
        let now = (self.now)();
        let mut pool = self.pool_state.lock();
        let st = pool.entry(account_id.to_string()).or_default();
        let (cooldown, model_scoped, failover, reason) = classify_account_error(status, body, retry_after, st.backoff_level, now);
        st.error_count += 1;
        st.last_error_at = now.timestamp_millis();
        st.last_error_code = status as i64;
        st.last_error = sanitize_pool_error(&reason, body);
        if !cooldown.is_zero() {
            let key = if model_scoped && !model.is_empty() { model } else { POOL_LOCK_ALL };
            st.model_locks.insert(key.to_string(), now.timestamp_millis() + cooldown.as_millis() as i64);
            if st.backoff_level < BACKOFF_MAX_LEVEL {
                st.backoff_level += 1;
            }
        }
        (failover, cooldown)
    }

    /// A healthy response clears the model and account-wide locks and resets
    /// backoff once no locks remain.
    pub fn mark_account_success(&self, account_id: &str, model: &str) {
        let now = self.now_ms();
        let mut pool = self.pool_state.lock();
        let st = pool.entry(account_id.to_string()).or_default();
        st.request_count += 1;
        st.model_locks.remove(model);
        st.model_locks.remove(POOL_LOCK_ALL);
        st.prune(now);
        if st.model_locks.is_empty() {
            st.backoff_level = 0;
            st.last_error.clear();
            st.last_error_code = 0;
        }
    }
}

impl std::fmt::Display for TokenAttemptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.err)
    }
}
impl std::error::Error for TokenAttemptError {}
