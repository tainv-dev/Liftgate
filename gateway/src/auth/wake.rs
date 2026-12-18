//! Optional wake-up. ChatGPT's 5-hour session window only starts counting
//! at an account's first request. When an account's window is idle (0%
//! used), one tiny request starts it now, so it resets 5 hours from now
//! rather than 5 hours after the first real request. Off by default.

use super::*;
use serde_json::json;

/// How often the gateway checks for idle accounts while wake-up is on.
pub const WAKE_CHECK_INTERVAL: Duration = Duration::from_secs(5 * 60);
const WAKE_RETRY_AFTER_FAILURE: Duration = Duration::from_secs(30 * 60);
const DEFAULT_SESSION_WINDOW_SECS: i64 = 5 * 3600;
/// Clock skew and lookup latency allowed when comparing reset times.
const RUNNING_SLACK_MS: i64 = 2 * 60 * 1000;
const WAKE_INSTRUCTIONS: &str = "Reply with the single word OK.";

/// The model and reasoning effort used for wake-up requests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WakeModel {
    pub id: String,
    /// Empty sends no reasoning block.
    pub effort: String,
}

/// Outcome for one account that was due a wake-up.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WakeResult {
    pub account_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// True when the 5-hour session window has not started (nothing used) and
/// the weekly window still has room; a request cannot help otherwise.
pub fn session_window_idle(u: &ChatGPTAccountUsage) -> bool {
    if u.status != "ok" || u.limit_reached {
        return false;
    }
    let Some(session) = u.quotas.get("session") else { return false };
    session.used_pct <= 0.0 && u.quotas.get("weekly").is_none_or(|w| w.remaining_pct > 0.0)
}

fn reset_ms(w: &QuotaWindow) -> i64 {
    DateTime::parse_from_rfc3339(&w.reset_at).map(|t| t.timestamp_millis()).unwrap_or(0)
}

/// A tiny request rounds to 0% used, so usage alone cannot tell a running
/// window from an idle one. An idle window reports its reset a full window
/// from now (it moves on every lookup); a running one keeps a fixed reset
/// that is closer than that.
pub(crate) fn window_already_running(w: &QuotaWindow, now_ms: i64) -> bool {
    let window = if w.window_seconds > 0 { w.window_seconds } else { DEFAULT_SESSION_WINDOW_SECS };
    let reset = reset_ms(w);
    reset > now_ms && reset + RUNNING_SLACK_MS < now_ms + window * 1000
}

impl SiwcManager {
    /// Wakes every enabled Codex account whose session window is idle.
    /// An account is checked again only after its window resets, so a
    /// running window costs at most one quota lookup per reset.
    pub async fn wake_idle_accounts(&self, model: &WakeModel) -> Result<Vec<WakeResult>> {
        let accounts = self.read_store()?.accounts;
        let eligible: Vec<_> = accounts.iter().filter(|a| !a.disabled && a.status != "reauth_required" && !a.access_token.is_empty() && normalize_auth_mode(&a.auth_mode) == AUTH_MODE_CODEX).collect();
        if eligible.is_empty() {
            return Ok(vec![]); // Nothing to wake: no need for a model either.
        }
        if model.id.trim().is_empty() {
            bail!("no enabled ChatGPT subscription model to send the wake-up request with");
        }
        let mut out = vec![];
        for a in eligible {
            if self.pool_state.lock().get(&a.id).is_some_and(|st| st.wake_after > self.now_ms()) {
                continue;
            }
            let usage = self.fetch_account_usage(&a.id, true).await?;
            if usage.status != "ok" {
                continue; // Quota unknown: look again on the next check.
            }
            let session = usage.quotas.get("session").cloned().unwrap_or_default();
            if !session_window_idle(&usage) || window_already_running(&session, self.now_ms()) {
                // Running (or blocked by the weekly limit): wait for the reset.
                let reset = reset_ms(&session);
                if reset > self.now_ms() {
                    self.pool_state.lock().entry(a.id.clone()).or_default().wake_after = reset;
                }
                continue;
            }
            let res = self.send_wake(&a.id, model).await;
            let now = self.now_ms();
            let window = if session.window_seconds > 0 { session.window_seconds } else { DEFAULT_SESSION_WINDOW_SECS };
            {
                let mut pool = self.pool_state.lock();
                let st = pool.entry(a.id.clone()).or_default();
                if res.is_ok() {
                    st.last_wake_at = now;
                    st.wake_after = now + window * 1000;
                } else {
                    st.wake_after = now + WAKE_RETRY_AFTER_FAILURE.as_millis() as i64;
                }
            }
            self.usage_cache.lock().remove(&a.id);
            out.push(WakeResult { account_id: a.id.clone(), ok: res.is_ok(), message: res.err().map(|e| e.to_string()).unwrap_or_default() });
        }
        Ok(out)
    }

    async fn send_wake(&self, account_id: &str, model: &WakeModel) -> Result<()> {
        let mut tok = self.token_for_account(account_id).await?;
        let mut res = self.wake_request(&tok, model).await?;
        if res.0 == 401
            && let Ok(t) = self.refresh_token_for_account(account_id, &tok.access_token).await
        {
            tok = t;
            res = self.wake_request(&tok, model).await?;
        }
        let (status, completed) = res;
        if !(200..300).contains(&status) {
            bail!("wake-up request failed (HTTP {status})");
        }
        if !completed {
            bail!("wake-up response did not complete");
        }
        Ok(())
    }

    /// One minimal Codex request; returns (HTTP status, stream completed).
    async fn wake_request(&self, tok: &TokenInfo, model: &WakeModel) -> Result<(u16, bool)> {
        let mut body = json!({
            "model": model.id,
            "instructions": WAKE_INSTRUCTIONS,
            "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "ping"}]}],
            "stream": true,
            "store": false,
        });
        if !model.effort.is_empty() {
            body["reasoning"] = json!({"effort": model.effort});
        }
        let rb = self.http.post(self.codex_responses_url()).bearer_auth(&tok.access_token).header("accept", "text/event-stream").json(&body);
        let resp = apply_codex_headers(rb, &tok.chatgpt_account_id, "").send().await?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Ok((status, text.contains("response.completed")))
    }
}
