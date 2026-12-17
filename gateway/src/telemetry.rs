//! Request telemetry: redacted operational metadata only (never prompt/code content).

use crate::fsutil;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;

const MAX_RECENT_REQUESTS: usize = 200;
const REF_IN_PER_M: f64 = 3.0;
const REF_OUT_PER_M: f64 = 15.0;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct RequestEvent {
    pub id: String,
    pub timestamp: Option<DateTime<Utc>>,
    pub requested_model: String,
    pub provider_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub account_id: String,
    pub model_id: String,
    pub model_ref: String,
    pub route_reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    pub stream: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub fallback_used: bool,
    pub status_code: i64,
    pub latency_ms: i64,
    #[serde(rename = "ttftMs", skip_serializing_if = "is_zero")]
    pub ttft_ms: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_create_tokens: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub context_window: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

impl RequestEvent {
    fn is_error(&self) -> bool {
        self.status_code >= 400 || !self.error.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ContextSnapshot {
    pub model_ref: String,
    pub prompt_tokens: i64,
    pub context_window: i64,
    pub fill_pct: f64,
    /// "healthy", "watch", "compact".
    pub advice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SavingsSnapshot {
    #[serde(rename = "totalEquivUsd")]
    pub total_equiv_usd: f64,
    #[serde(rename = "cacheSavedUsd")]
    pub cache_saved_usd: f64,
    pub ref_input_per_m: f64,
    pub ref_output_per_m: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelStats {
    pub model_ref: String,
    pub provider_id: String,
    pub model_id: String,
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_create_tokens: i64,
    pub cache_hit_rate_pct: f64,
    pub avg_latency_ms: i64,
    #[serde(rename = "avgTtftMs")]
    pub avg_ttft_ms: i64,
    pub total_latency_ms: i64,
    #[serde(rename = "totalTtftMs")]
    pub total_ttft_ms: i64,
    #[serde(rename = "ttftCount")]
    pub ttft_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderStats {
    pub provider_id: String,
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_create_tokens: i64,
    pub cache_hit_rate_pct: f64,
    pub avg_latency_ms: i64,
    #[serde(rename = "avgTtftMs")]
    pub avg_ttft_ms: i64,
    #[serde(rename = "equivUsd")]
    pub equiv_usd: f64,
    #[serde(rename = "cacheSavedUsd")]
    pub cache_saved_usd: f64,
    pub model_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountStats {
    pub provider_id: String,
    pub account_id: String,
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_create_tokens: i64,
    pub cache_hit_rate_pct: f64,
    pub avg_latency_ms: i64,
    #[serde(rename = "avgTtftMs")]
    pub avg_ttft_ms: i64,
    pub total_latency_ms: i64,
    #[serde(rename = "totalTtftMs")]
    pub total_ttft_ms: i64,
    #[serde(rename = "ttftCount")]
    pub ttft_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_request_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TimeBucket {
    /// YYYY-MM-DD or YYYY-MM-DDTHH.
    pub key: String,
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub started_at: Option<DateTime<Utc>>,
    pub total_requests: i64,
    pub total_errors: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    #[serde(rename = "totalCacheReadTokens")]
    pub total_cache_read: i64,
    #[serde(rename = "totalCacheCreateTokens")]
    pub total_cache_create: i64,
    pub overall_cache_hit_pct: f64,
    pub avg_latency_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_context: Option<ContextSnapshot>,
    pub savings: SavingsSnapshot,
    pub by_provider: Vec<ProviderStats>,
    pub by_account: Vec<AccountStats>,
    pub by_model: Vec<ModelStats>,
    pub hourly: Vec<TimeBucket>,
    pub daily: Vec<TimeBucket>,
    pub recent_requests: Vec<RequestEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PersistedState {
    total_requests: i64,
    total_errors: i64,
    total_input: i64,
    total_output: i64,
    total_cache_read: i64,
    total_cache_create: i64,
    total_latency_ms: i64,
    by_model: BTreeMap<String, ModelStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_account: Option<BTreeMap<String, AccountStats>>,
    hourly: BTreeMap<String, TimeBucket>,
    daily: BTreeMap<String, TimeBucket>,
    recent: Vec<RequestEvent>,
}

struct Inner {
    state: PersistedState,
    flush_scheduled: bool,
    dirty: bool,
    dirty_seq: u64,
    generation: u64,
}

pub struct Store {
    file_path: Option<PathBuf>,
    started_at: DateTime<Utc>,
    inner: Mutex<Inner>,
    write_mu: Mutex<()>,
    events: broadcast::Sender<RequestEvent>,
}

fn add_account_event(m: &mut BTreeMap<String, AccountStats>, ev: &RequestEvent) {
    if ev.account_id.is_empty() {
        return;
    }
    let a = m.entry(format!("{}::{}", ev.provider_id, ev.account_id)).or_insert_with(|| AccountStats { provider_id: ev.provider_id.clone(), account_id: ev.account_id.clone(), ..Default::default() });
    a.requests += 1;
    if ev.is_error() {
        a.errors += 1;
    }
    a.input_tokens += ev.input_tokens;
    a.output_tokens += ev.output_tokens;
    a.cache_read_tokens += ev.cache_read_tokens;
    a.cache_create_tokens += ev.cache_create_tokens;
    a.total_latency_ms += ev.latency_ms;
    if ev.ttft_ms > 0 {
        a.total_ttft_ms += ev.ttft_ms;
        a.ttft_count += 1;
    }
    if ev.timestamp > a.last_request_at {
        a.last_request_at = ev.timestamp;
    }
}

fn add_bucket(b: &mut TimeBucket, ev: &RequestEvent) {
    b.requests += 1;
    if ev.is_error() {
        b.errors += 1;
    }
    b.input_tokens += ev.input_tokens;
    b.output_tokens += ev.output_tokens;
    b.cache_read_tokens += ev.cache_read_tokens;
}

fn sorted_buckets(m: &BTreeMap<String, TimeBucket>, limit: usize) -> Vec<TimeBucket> {
    let skip = m.len().saturating_sub(limit);
    m.values().skip(skip).cloned().collect()
}

fn hit_pct(read: i64, input: i64, create: i64) -> f64 {
    let denom = input + read + create;
    if denom > 0 { read as f64 * 100.0 / denom as f64 } else { 0.0 }
}

impl Store {
    pub fn new(data_dir: Option<PathBuf>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        let s = Arc::new(Self {
            file_path: data_dir.map(|d| d.join("metrics.json")),
            started_at: Utc::now(),
            inner: Mutex::new(Inner { state: PersistedState::default(), flush_scheduled: false, dirty: false, dirty_seq: 0, generation: 0 }),
            write_mu: Mutex::new(()),
            events: tx,
        });
        s.load();
        s
    }

    fn load(&self) {
        let Some(path) = &self.file_path else { return };
        let Ok(raw) = std::fs::read(path) else { return };
        let mut st: PersistedState = match crate::jsonutil::from_slice_lenient(&raw) {
            Ok(s) => s,
            Err(_) => {
                let _ = fsutil::write_atomic(&path.with_extension("json.bad"), &raw, "metrics-bad");
                return;
            }
        };
        if st.by_account.is_none() {
            // Backfill per-account counters from recent history (older metrics.json).
            let mut m = BTreeMap::new();
            for ev in &st.recent {
                add_account_event(&mut m, ev);
            }
            st.by_account = Some(m);
        }
        self.inner.lock().state = st;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RequestEvent> {
        self.events.subscribe()
    }

    pub fn record(self: &Arc<Self>, mut ev: RequestEvent) {
        let ts = *ev.timestamp.get_or_insert_with(Utc::now);
        {
            let mut g = self.inner.lock();
            let st = &mut g.state;
            st.total_requests += 1;
            if ev.is_error() {
                st.total_errors += 1;
            }
            st.total_input += ev.input_tokens;
            st.total_output += ev.output_tokens;
            st.total_cache_read += ev.cache_read_tokens;
            st.total_cache_create += ev.cache_create_tokens;
            st.total_latency_ms += ev.latency_ms;

            let r = if ev.model_ref.is_empty() { format!("{}/{}", ev.provider_id, ev.model_id) } else { ev.model_ref.clone() };
            let ms = st.by_model.entry(r.clone()).or_insert_with(|| ModelStats { model_ref: r, provider_id: ev.provider_id.clone(), model_id: ev.model_id.clone(), ..Default::default() });
            ms.requests += 1;
            if ev.is_error() {
                ms.errors += 1;
            }
            ms.input_tokens += ev.input_tokens;
            ms.output_tokens += ev.output_tokens;
            ms.cache_read_tokens += ev.cache_read_tokens;
            ms.cache_create_tokens += ev.cache_create_tokens;
            ms.total_latency_ms += ev.latency_ms;
            if ev.ttft_ms > 0 {
                ms.total_ttft_ms += ev.ttft_ms;
                ms.ttft_count += 1;
            }
            if !ev.account_id.is_empty() {
                add_account_event(st.by_account.get_or_insert_with(BTreeMap::new), &ev);
            }
            let hour_key = ts.format("%Y-%m-%dT%H").to_string();
            add_bucket(st.hourly.entry(hour_key.clone()).or_insert_with(|| TimeBucket { key: hour_key, ..Default::default() }), &ev);
            let day_key = ts.format("%Y-%m-%d").to_string();
            add_bucket(st.daily.entry(day_key.clone()).or_insert_with(|| TimeBucket { key: day_key, ..Default::default() }), &ev);

            // Keep 48h hourly and 30d daily buckets.
            let hour_cut = (ts - ChronoDuration::hours(48)).format("%Y-%m-%dT%H").to_string();
            st.hourly.retain(|k, _| *k >= hour_cut);
            let day_cut = (ts - ChronoDuration::days(30)).format("%Y-%m-%d").to_string();
            st.daily.retain(|k, _| *k >= day_cut);

            st.recent.insert(0, ev.clone());
            st.recent.truncate(MAX_RECENT_REQUESTS);
            g.dirty_seq += 1;
            if self.file_path.is_some() {
                g.dirty = true;
                if !g.flush_scheduled {
                    g.flush_scheduled = true;
                    let me = Arc::clone(self);
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(400));
                        me.flush();
                    });
                }
            }
        }
        let _ = self.events.send(ev);
    }

    /// Persists pending changes immediately (shutdown, tests).
    pub fn flush(&self) {
        let Some(path) = &self.file_path else { return };
        let (data, generation, seq) = {
            let mut g = self.inner.lock();
            g.flush_scheduled = false;
            if !g.dirty {
                return;
            }
            match serde_json::to_vec(&g.state) {
                Ok(d) => (d, g.generation, g.dirty_seq),
                Err(_) => return,
            }
        };
        let _w = self.write_mu.lock();
        if self.inner.lock().generation != generation {
            return;
        }
        if fsutil::write_atomic(path, &data, "metrics").is_err() {
            return;
        }
        let mut g = self.inner.lock();
        if g.generation == generation && g.dirty_seq == seq {
            g.dirty = false;
        }
    }

    pub fn reset(&self) {
        let data = {
            let mut g = self.inner.lock();
            g.state = PersistedState { by_account: Some(BTreeMap::new()), ..Default::default() };
            g.dirty = false;
            g.dirty_seq += 1;
            g.generation += 1;
            serde_json::to_vec(&g.state).unwrap_or_default()
        };
        if let Some(path) = &self.file_path {
            let _w = self.write_mu.lock();
            let _ = fsutil::write_atomic(path, &data, "metrics");
        }
    }

    pub fn summary(&self, recent_limit: usize) -> Summary {
        let g = self.inner.lock();
        let st = &g.state;
        let recent_limit = if recent_limit == 0 || recent_limit > MAX_RECENT_REQUESTS { 50 } else { recent_limit };
        let mut sum = Summary {
            started_at: Some(self.started_at),
            total_requests: st.total_requests,
            total_errors: st.total_errors,
            total_input_tokens: st.total_input,
            total_output_tokens: st.total_output,
            total_cache_read: st.total_cache_read,
            total_cache_create: st.total_cache_create,
            ..Default::default()
        };
        if sum.total_requests > 0 {
            sum.avg_latency_ms = st.total_latency_ms / sum.total_requests;
        }
        let total_prompt = sum.total_input_tokens + sum.total_cache_read + sum.total_cache_create;
        sum.overall_cache_hit_pct = hit_pct(sum.total_cache_read, sum.total_input_tokens, sum.total_cache_create);
        sum.savings = SavingsSnapshot {
            total_equiv_usd: total_prompt as f64 / 1e6 * REF_IN_PER_M + sum.total_output_tokens as f64 / 1e6 * REF_OUT_PER_M,
            cache_saved_usd: sum.total_cache_read as f64 / 1e6 * (REF_IN_PER_M * 0.90),
            ref_input_per_m: REF_IN_PER_M,
            ref_output_per_m: REF_OUT_PER_M,
        };

        // Latest non-background context window meter.
        for ev in &st.recent {
            if ev.status_code >= 400 || ev.route_reason == "background-guard" {
                continue;
            }
            let prompt = ev.input_tokens + ev.cache_read_tokens + ev.cache_create_tokens;
            if prompt <= 0 {
                continue;
            }
            let win = if ev.context_window > 0 { ev.context_window } else { 1_000_000 };
            let pct = prompt as f64 * 100.0 / win as f64;
            let advice = if pct >= 60.0 || prompt >= 400_000 {
                "compact"
            } else if pct >= 25.0 || prompt >= 180_000 {
                "watch"
            } else {
                "healthy"
            };
            sum.latest_context = Some(ContextSnapshot { model_ref: ev.model_ref.clone(), prompt_tokens: prompt, context_window: win, fill_pct: pct, advice: advice.into() });
            break;
        }

        struct Acc {
            stats: ProviderStats,
            lat: i64,
            ttft: i64,
            ttft_n: i64,
        }
        let mut prov: BTreeMap<String, Acc> = BTreeMap::new();
        for ms in st.by_model.values() {
            let mut cp = ms.clone();
            if cp.requests > 0 {
                cp.avg_latency_ms = cp.total_latency_ms / cp.requests;
            }
            if cp.ttft_count > 0 {
                cp.avg_ttft_ms = cp.total_ttft_ms / cp.ttft_count;
            }
            cp.cache_hit_rate_pct = hit_pct(cp.cache_read_tokens, cp.input_tokens, cp.cache_create_tokens);
            let pid = if cp.provider_id.is_empty() { "unknown".to_string() } else { cp.provider_id.clone() };
            let a = prov.entry(pid.clone()).or_insert_with(|| Acc { stats: ProviderStats { provider_id: pid, ..Default::default() }, lat: 0, ttft: 0, ttft_n: 0 });
            a.stats.requests += cp.requests;
            a.stats.errors += cp.errors;
            a.stats.input_tokens += cp.input_tokens;
            a.stats.output_tokens += cp.output_tokens;
            a.stats.cache_read_tokens += cp.cache_read_tokens;
            a.stats.cache_create_tokens += cp.cache_create_tokens;
            a.stats.model_count += 1;
            a.lat += cp.total_latency_ms;
            a.ttft += cp.total_ttft_ms;
            a.ttft_n += cp.ttft_count;
            sum.by_model.push(cp);
        }
        sum.by_model.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.model_ref.cmp(&b.model_ref)));

        for (_, a) in prov {
            let mut ps = a.stats;
            if ps.requests > 0 {
                ps.avg_latency_ms = a.lat / ps.requests;
            }
            if a.ttft_n > 0 {
                ps.avg_ttft_ms = a.ttft / a.ttft_n;
            }
            let p_prompt = ps.input_tokens + ps.cache_read_tokens + ps.cache_create_tokens;
            ps.cache_hit_rate_pct = hit_pct(ps.cache_read_tokens, ps.input_tokens, ps.cache_create_tokens);
            ps.equiv_usd = p_prompt as f64 / 1e6 * REF_IN_PER_M + ps.output_tokens as f64 / 1e6 * REF_OUT_PER_M;
            ps.cache_saved_usd = ps.cache_read_tokens as f64 / 1e6 * (REF_IN_PER_M * 0.90);
            sum.by_provider.push(ps);
        }
        sum.by_provider.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.provider_id.cmp(&b.provider_id)));

        if let Some(by_account) = &st.by_account {
            for a in by_account.values() {
                let mut cp = a.clone();
                if cp.requests > 0 {
                    cp.avg_latency_ms = cp.total_latency_ms / cp.requests;
                }
                if cp.ttft_count > 0 {
                    cp.avg_ttft_ms = cp.total_ttft_ms / cp.ttft_count;
                }
                cp.cache_hit_rate_pct = hit_pct(cp.cache_read_tokens, cp.input_tokens, cp.cache_create_tokens);
                sum.by_account.push(cp);
            }
        }
        sum.by_account.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.account_id.cmp(&b.account_id)));

        sum.hourly = sorted_buckets(&st.hourly, 24);
        sum.daily = sorted_buckets(&st.daily, 14);
        sum.recent_requests = st.recent.iter().take(recent_limit).cloned().collect();
        sum
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Best effort: the background flush thread holds an Arc, so this only
        // runs once nothing is pending.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(model: &str, account: &str, status: i64) -> RequestEvent {
        RequestEvent {
            provider_id: "chatgpt-sub".into(),
            account_id: account.into(),
            model_id: model.into(),
            model_ref: format!("chatgpt-sub/{model}"),
            status_code: status,
            latency_ms: 100,
            ttft_ms: 20,
            input_tokens: 1000,
            output_tokens: 50,
            cache_read_tokens: 3000,
            context_window: 272_000,
            ..Default::default()
        }
    }

    #[test]
    fn aggregates_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(Some(dir.path().to_path_buf()));
        s.record(ev("gpt-6-luna", "acc1", 200));
        s.record(ev("gpt-6-luna", "acc2", 200));
        s.record(ev("gpt-5.6-terra", "acc1", 429));
        s.flush();

        let sum = s.summary(10);
        assert_eq!(sum.total_requests, 3);
        assert_eq!(sum.total_errors, 1);
        assert_eq!(sum.by_model[0].model_id, "gpt-6-luna");
        assert_eq!(sum.by_model[0].requests, 2);
        assert_eq!(sum.by_provider.len(), 1);
        assert_eq!(sum.by_account.len(), 2);
        assert!((sum.overall_cache_hit_pct - 75.0).abs() < 1e-9);
        assert_eq!(sum.latest_context.unwrap().advice, "healthy");

        let s2 = Store::new(Some(dir.path().to_path_buf()));
        assert_eq!(s2.summary(10).total_requests, 3);
        s2.reset();
        assert_eq!(Store::new(Some(dir.path().to_path_buf())).summary(10).total_requests, 0);
    }

    #[test]
    fn event_json_shape() {
        let v = serde_json::to_value(ev("m", "", 200)).unwrap();
        assert!(v.get("accountId").is_none());
        assert_eq!(v["ttftMs"], 20);
        assert_eq!(v["modelRef"], "chatgpt-sub/m");
    }
}
