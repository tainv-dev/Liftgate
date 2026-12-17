//! Per-provider circuit breakers, sliding-window rate limit and concurrency cap.

use crate::config::GuardrailConfig;
use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BreakerState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    pub provider_id: String,
    pub state: BreakerState,
    pub consecutive_failures: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_success_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_failure_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_until: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct ProviderBreaker {
    consecutive_failures: i64,
    open_until: Option<Instant>,
    open_until_wall: Option<DateTime<Utc>>,
    probing: bool,
    probe_started_at: Option<Instant>,
    last_error: String,
    last_success_at: Option<DateTime<Utc>>,
    last_failure_at: Option<DateTime<Utc>>,
}

/// Safety net: a half-open probe whose outcome is never recorded expires after
/// this long so the provider cannot be excluded from routing forever.
const HALF_OPEN_PROBE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

struct Inner {
    cfg: GuardrailConfig,
    breakers: HashMap<String, ProviderBreaker>,
    window: Vec<Instant>,
    in_flight: i64,
}

#[derive(Clone)]
pub struct Guard {
    inner: Arc<Mutex<Inner>>,
}

/// Releases one in-flight slot when dropped.
#[derive(Debug)]
pub struct Permit {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Guard(in_flight={})", self.in_flight)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut g = self.inner.lock();
        if g.in_flight > 0 {
            g.in_flight -= 1;
        }
    }
}

impl Guard {
    pub fn new(cfg: GuardrailConfig) -> Self {
        Self { inner: Arc::new(Mutex::new(Inner { cfg, breakers: HashMap::new(), window: vec![], in_flight: 0 })) }
    }

    pub fn update_config(&self, cfg: GuardrailConfig) {
        self.inner.lock().cfg = cfg;
    }

    /// Checks the global rate limit and concurrency cap.
    pub fn acquire(&self) -> Result<Permit> {
        let mut g = self.inner.lock();
        let now = Instant::now();
        g.window.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        let (rpm, conc) = (g.cfg.max_requests_per_minute, g.cfg.max_concurrent);
        if rpm > 0 && g.window.len() as i64 >= rpm {
            bail!("guardrail: rate limit exceeded ({rpm} req/min) — runaway loop protection active");
        }
        if conc > 0 && g.in_flight >= conc {
            bail!("guardrail: concurrency limit reached ({conc} active requests)");
        }
        g.window.push(now);
        g.in_flight += 1;
        Ok(Permit { inner: self.inner.clone() })
    }

    pub fn in_flight(&self) -> i64 {
        self.inner.lock().in_flight
    }

    /// Whether the provider may be used now. In half-open state at most one
    /// probe is granted until its outcome is recorded.
    pub fn allow_provider(&self, provider_id: &str) -> bool {
        let mut g = self.inner.lock();
        let Some(b) = g.breakers.get_mut(provider_id) else { return true };
        let Some(open_until) = b.open_until else { return true };
        let now = Instant::now();
        if now < open_until {
            return false;
        }
        if b.probing && b.probe_started_at.is_some_and(|s| now.duration_since(s) < HALF_OPEN_PROBE_TIMEOUT) {
            return false;
        }
        b.probing = true;
        b.probe_started_at = Some(now);
        true
    }

    pub fn record_success(&self, provider_id: &str) {
        let mut g = self.inner.lock();
        let b = g.breakers.entry(provider_id.to_string()).or_default();
        b.consecutive_failures = 0;
        b.open_until = None;
        b.open_until_wall = None;
        b.probing = false;
        b.probe_started_at = None;
        b.last_error.clear();
        b.last_success_at = Some(Utc::now());
    }

    /// Releases a half-open probe slot without changing failure state. Call it
    /// for outcomes that are neither upstream failure nor success (4xx, cancel).
    pub fn record_neutral(&self, provider_id: &str) {
        if let Some(b) = self.inner.lock().breakers.get_mut(provider_id) {
            b.probing = false;
            b.probe_started_at = None;
        }
    }

    pub fn record_failure(&self, provider_id: &str, err_summary: &str) {
        let mut g = self.inner.lock();
        let limit = if g.cfg.breaker_failure_limit <= 0 { 5 } else { g.cfg.breaker_failure_limit };
        let cooldown_s = if g.cfg.breaker_cooldown_sec <= 0 { 30 } else { g.cfg.breaker_cooldown_sec };
        let b = g.breakers.entry(provider_id.to_string()).or_default();
        let now = Instant::now();
        b.consecutive_failures += 1;
        b.probing = false;
        b.probe_started_at = None;
        b.last_failure_at = Some(Utc::now());
        b.last_error = err_summary.to_string();
        if b.consecutive_failures >= limit && b.open_until.is_none_or(|u| now >= u) {
            let cd = Duration::from_secs(cooldown_s as u64);
            b.open_until = Some(now + cd);
            b.open_until_wall = Some(Utc::now() + chrono::Duration::seconds(cooldown_s));
        }
    }

    pub fn reset_all(&self) {
        for b in self.inner.lock().breakers.values_mut() {
            b.consecutive_failures = 0;
            b.open_until = None;
            b.open_until_wall = None;
            b.probing = false;
            b.probe_started_at = None;
            b.last_error.clear();
        }
    }

    pub fn snapshot(&self, provider_ids: &[String]) -> Vec<ProviderHealth> {
        let g = self.inner.lock();
        let now = Instant::now();
        provider_ids
            .iter()
            .map(|pid| {
                let mut h = ProviderHealth {
                    provider_id: pid.clone(),
                    state: BreakerState::Closed,
                    consecutive_failures: 0,
                    last_error: String::new(),
                    last_success_at: None,
                    last_failure_at: None,
                    open_until: None,
                };
                if let Some(b) = g.breakers.get(pid) {
                    h.consecutive_failures = b.consecutive_failures;
                    h.last_error = b.last_error.clone();
                    h.last_success_at = b.last_success_at;
                    h.last_failure_at = b.last_failure_at;
                    if let Some(u) = b.open_until {
                        if now < u {
                            h.state = BreakerState::Open;
                            h.open_until = b.open_until_wall;
                        } else {
                            h.state = BreakerState::HalfOpen;
                        }
                    }
                }
                h
            })
            .collect()
    }

    #[cfg(test)]
    pub fn set_cooldown_elapsed_for_test(&self, provider_id: &str) {
        if let Some(b) = self.inner.lock().breakers.get_mut(provider_id) {
            b.open_until = Some(Instant::now() - Duration::from_millis(1));
        }
    }

    #[cfg(test)]
    pub fn set_probe_age_for_test(&self, provider_id: &str, age: Duration) {
        if let Some(b) = self.inner.lock().breakers.get_mut(provider_id) {
            b.probe_started_at = Some(Instant::now() - age);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> GuardrailConfig {
        GuardrailConfig { max_requests_per_minute: 3, max_concurrent: 2, breaker_failure_limit: 2, breaker_cooldown_sec: 30, max_retries: 1 }
    }

    #[test]
    fn rate_and_concurrency_limits() {
        let g = Guard::new(cfg());
        let a = g.acquire().unwrap();
        let _b = g.acquire().unwrap();
        assert!(g.acquire().unwrap_err().to_string().contains("concurrency"));
        drop(a);
        let _c = g.acquire().unwrap();
        assert_eq!(g.in_flight(), 2);
        drop(_c);
        assert!(g.acquire().unwrap_err().to_string().contains("rate limit"));
    }

    #[test]
    fn breaker_opens_half_opens_and_recovers() {
        let g = Guard::new(cfg());
        g.record_failure("p", "500");
        assert!(g.allow_provider("p"));
        g.record_failure("p", "500");
        assert!(!g.allow_provider("p"));
        assert_eq!(g.snapshot(&["p".into()])[0].state, BreakerState::Open);
        g.set_cooldown_elapsed_for_test("p");
        assert!(g.allow_provider("p")); // probe granted
        assert!(!g.allow_provider("p")); // only one probe
        g.record_neutral("p");
        assert!(g.allow_provider("p"));
        g.set_probe_age_for_test("p", HALF_OPEN_PROBE_TIMEOUT + Duration::from_secs(1));
        assert!(g.allow_provider("p")); // leaked probe expires
        g.record_success("p");
        assert!(g.allow_provider("p"));
        assert_eq!(g.snapshot(&["p".into()])[0].state, BreakerState::Closed);
        let v = serde_json::to_value(g.snapshot(&["p".into()])).unwrap();
        assert_eq!(v[0]["state"], "closed");
    }
}
