//! Live ChatGPT/Codex quota (chatgpt.com/backend-api/wham/usage).

use super::*;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const DEFAULT_CODEX_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const USAGE_CACHE_TTL_SECS: i64 = 60;
const USAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// A normalized percentage window (5-hour session, 7-day weekly, ...).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct QuotaWindow {
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reset_at: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub window_seconds: i64,
}

/// Secret-free per-account quota snapshot.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatGPTAccountUsage {
    pub account_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub auth_mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_type: String,
    /// ok | unavailable | unsupported | error
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub limit_reached: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review_limit_reached: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spark_limit_reached: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub reset_credits: i64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub quotas: BTreeMap<String, QuotaWindow>,
    pub fetched_at: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl SiwcManager {
    fn usage_url(&self) -> String {
        let u = self.codex_usage_url.trim();
        if u.is_empty() { DEFAULT_CODEX_USAGE_URL.into() } else { u.into() }
    }

    /// Live quota for all accounts in parallel, preserving account order.
    pub async fn fetch_all_chatgpt_usage(&self, force: bool) -> Result<Vec<ChatGPTAccountUsage>> {
        let accounts = self.list()?;
        let sem = tokio::sync::Semaphore::new(4);
        let futs = accounts.into_iter().map(|a| {
            let sem = &sem;
            async move {
                let _permit = sem.acquire().await;
                self.fetch_account_usage_summary(&a, force).await
            }
        });
        Ok(futures_util::future::join_all(futs).await)
    }

    pub async fn fetch_account_usage(&self, account_id: &str, force: bool) -> Result<ChatGPTAccountUsage> {
        let acct = self.list()?.into_iter().find(|a| a.id == account_id).ok_or_else(|| not_found(account_id))?;
        Ok(self.fetch_account_usage_summary(&acct, force).await)
    }

    async fn fetch_account_usage_summary(&self, acct: &AccountSummary, force: bool) -> ChatGPTAccountUsage {
        let now = (self.now)();
        let mut base = ChatGPTAccountUsage {
            account_id: acct.id.clone(),
            email: acct.email.clone(),
            name: acct.name.clone(),
            auth_mode: normalize_auth_mode(&acct.auth_mode).into(),
            plan_type: acct.plan_type.clone(),
            fetched_at: rfc3339(now),
            ..Default::default()
        };
        if base.auth_mode != AUTH_MODE_CODEX {
            base.status = "unsupported".into();
            base.message = "Live quota API applies to Codex OAuth accounts; local request telemetry is tracked below.".into();
            return base;
        }
        if acct.status == "reauth_required" {
            base.status = "error".into();
            base.message = "Re-authorization required for this account.".into();
            return base;
        }
        if !force
            && let Some((u, exp)) = self.usage_cache.lock().get(&acct.id)
            && now < *exp
        {
            let mut cp = u.clone();
            cp.cached = true;
            return cp;
        }
        let work = async {
            let mut tok = self.token_for_account(&acct.id).await.map_err(|e| ("error", e.to_string()))?;
            let mut res = self.codex_usage_request(&tok).await;
            if matches!(res, Ok((401, _)))
                && let Ok(t) = self.refresh_token_for_account(&acct.id, &tok.access_token).await
            {
                tok = t;
                res = self.codex_usage_request(&tok).await;
            }
            let (status, body) = res.map_err(|e| ("unavailable", format!("Usage check failed: {e}")))?;
            if !(200..300).contains(&status) {
                return Err(("unavailable", format!("Usage API temporarily unavailable (HTTP {status}).")));
            }
            parse_codex_usage(&body, &acct.plan_type).map_err(|e| ("unavailable", e.to_string()))
        };
        let parsed = match tokio::time::timeout(USAGE_REQUEST_TIMEOUT, work).await {
            Ok(Ok(p)) => p,
            Ok(Err((status, msg))) => {
                base.status = status.into();
                base.message = msg;
                return base;
            }
            Err(_) => {
                base.status = "unavailable".into();
                base.message = "Usage check failed: request timed out".into();
                return base;
            }
        };
        let mut out = parsed;
        out.account_id = acct.id.clone();
        out.email = acct.email.clone();
        out.name = acct.name.clone();
        out.auth_mode = base.auth_mode;
        if out.plan_type.is_empty() {
            out.plan_type = acct.plan_type.clone();
        }
        out.status = "ok".into();
        out.fetched_at = rfc3339((self.now)());
        out.cached = false;
        self.usage_cache.lock().insert(acct.id.clone(), (out.clone(), (self.now)() + chrono::Duration::seconds(USAGE_CACHE_TTL_SECS)));
        out
    }

    async fn codex_usage_request(&self, tok: &TokenInfo) -> Result<(u16, Vec<u8>)> {
        let rb = self.http.get(self.usage_url()).bearer_auth(&tok.access_token).header("accept", "application/json");
        let resp = apply_codex_headers(rb, &tok.chatgpt_account_id, "").send().await?;
        let status = resp.status().as_u16();
        let mut body = resp.bytes().await?.to_vec();
        body.truncate(1 << 20);
        Ok((status, body))
    }
}

fn as_str(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn as_f64(v: Option<&Value>, fallback: f64) -> f64 {
    let f = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    f.filter(|x| x.is_finite()).unwrap_or(fallback)
}

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(|x| x.as_object())
}

fn unwrap_rate_limit(b: Option<&Map<String, Value>>) -> Option<&Map<String, Value>> {
    b.map(|b| obj(b.get("rate_limit")).unwrap_or(b))
}

fn bucket_limit_reached(b: Option<&Map<String, Value>>) -> bool {
    unwrap_rate_limit(b).and_then(|b| b.get("limit_reached")).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn find_additional(doc: &Map<String, Value>, matches: impl Fn(&str) -> bool) -> Option<&Map<String, Value>> {
    doc.get("additional_rate_limits")?.as_array()?.iter().filter_map(|i| i.as_object()).find(|item| {
        let name = first_non_empty(&[&as_str(item.get("limit_name")), &as_str(item.get("metered_feature")), &as_str(item.get("id"))]).to_lowercase();
        !name.is_empty() && matches(&name)
    })
}

fn first_key<'a>(m: Option<&'a Map<String, Value>>, keys: &[&str]) -> Option<&'a Map<String, Value>> {
    let m = m?;
    keys.iter().find_map(|k| obj(m.get(*k)))
}

fn parse_reset_timestamp(v: Option<&Value>) -> String {
    let from_num = |x: f64| -> String {
        if x <= 0.0 || !x.is_finite() {
            return String::new();
        }
        let t = if x < 1e12 { DateTime::from_timestamp(x as i64, 0) } else { DateTime::from_timestamp_millis(x as i64) };
        t.map(rfc3339).unwrap_or_default()
    };
    match v {
        Some(Value::Number(n)) => from_num(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                return String::new();
            }
            if let Ok(n) = s.parse::<f64>()
                && n > 0.0
            {
                return from_num(n);
            }
            DateTime::parse_from_rfc3339(s).map(|t| rfc3339(t.with_timezone(&Utc))).unwrap_or_else(|_| s.to_string())
        }
        _ => String::new(),
    }
}

fn first_present<'a>(w: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| w.get(*k).filter(|v| !v.is_null()))
}

fn parse_quota_window(w: &Map<String, Value>) -> QuotaWindow {
    let used = as_f64(first_present(w, &["used_percent", "percent_used"]), 0.0).clamp(0.0, 100.0);
    let rem = (100.0 - used).max(0.0);
    QuotaWindow {
        used_pct: (used * 10.0).round() / 10.0,
        remaining_pct: (rem * 10.0).round() / 10.0,
        reset_at: parse_reset_timestamp(first_present(w, &["reset_at", "resets_at", "resetAt"])),
        window_seconds: as_f64(first_present(w, &["limit_window_seconds", "window_seconds"]), 0.0) as i64,
    }
}

fn extract_windows(dst: &mut BTreeMap<String, QuotaWindow>, prefix: &str, bucket: Option<&Map<String, Value>>) {
    let Some(inner) = unwrap_rate_limit(bucket) else { return };
    let pick = |names: [&str; 2]| first_key(Some(inner), &names).or_else(|| first_key(bucket, &names));
    let key = |k: &str| if prefix.is_empty() { k.to_string() } else { format!("{prefix}_{k}") };
    if let Some(p) = pick(["primary_window", "primary"]) {
        dst.insert(key("session"), parse_quota_window(p));
    }
    if let Some(s) = pick(["secondary_window", "secondary"]) {
        dst.insert(key("weekly"), parse_quota_window(s));
    }
}

/// Parses the usage endpoint JSON with the main / review / spark buckets.
pub fn parse_codex_usage(raw: &[u8], fallback_plan: &str) -> Result<ChatGPTAccountUsage> {
    let doc: Value = serde_json::from_slice(raw).map_err(|_| anyhow!("invalid usage JSON from ChatGPT"))?;
    let doc = doc.as_object().ok_or_else(|| anyhow!("invalid usage JSON from ChatGPT"))?;
    let by_id = obj(doc.get("rate_limits_by_limit_id"));
    let plan = first_non_empty(&[&as_str(doc.get("plan_type")), &as_str(obj(doc.get("summary")).and_then(|s| s.get("plan"))), fallback_plan]).to_string();

    let main = first_key(Some(doc), &["rate_limit", "rate_limits"]).or_else(|| first_key(by_id, &["codex"]));
    let review = first_key(Some(doc), &["code_review_rate_limit", "review_rate_limit"])
        .or_else(|| first_key(by_id, &["code_review", "codex_review", "review"]))
        .or_else(|| find_additional(doc, |n| n.contains("review")));
    let spark = first_key(Some(doc), &["spark_rate_limit", "gpt_5_3_codex_spark_rate_limit"])
        .or_else(|| first_key(by_id, &["gpt-5.3-codex-spark", "gpt_5_3_codex_spark", "spark"]))
        .or_else(|| find_additional(doc, |n| n.contains("spark")));

    let mut quotas = BTreeMap::new();
    extract_windows(&mut quotas, "", main);
    extract_windows(&mut quotas, "review", review);
    extract_windows(&mut quotas, "spark", spark);
    let credits = as_f64(obj(doc.get("rate_limit_reset_credits")).and_then(|c| c.get("available_count")), 0.0).max(0.0) as i64;
    Ok(ChatGPTAccountUsage {
        plan_type: plan,
        limit_reached: bucket_limit_reached(main),
        review_limit_reached: bucket_limit_reached(review),
        spark_limit_reached: bucket_limit_reached(spark),
        reset_credits: credits,
        quotas,
        ..Default::default()
    })
}
