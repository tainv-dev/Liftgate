//! Bounded, TTL-expiring LRU for provider replay data and thinking signatures.
//! Replay data never travels in Gemini `thoughtSignature` fields (see
//! docs/ARCHITECTURE.md §4) and is never written to disk.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

const DEFAULT_REPLAY_ENTRIES: usize = 4096;
const DEFAULT_REPLAY_BYTES: usize = 32 << 20;
const DEFAULT_REPLAY_TTL: Duration = Duration::from_secs(24 * 3600);

struct Entry {
    data: Vec<u8>,
    size: usize,
    expires: Instant,
}

struct Inner {
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
    bytes: usize,
}

pub struct ReplayCache {
    inner: Mutex<Inner>,
    max_entries: usize,
    max_bytes: usize,
    ttl: Duration,
}

/// Replay data for one OpenAI Responses function call: the call item itself
/// plus the reasoning items that preceded it in the same output.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ResponsesReplaySig {
    pub call: Value,
    pub prefix: Vec<Value>,
}

pub static DEFAULT_REPLAY_CACHE: LazyLock<ReplayCache> = LazyLock::new(|| ReplayCache::new(0, 0, Duration::ZERO));

/// Serializes JSON with object keys sorted (Go's encoding/json map order) so
/// hashes are stable regardless of the order a client sent keys in.
pub fn canonical_json(v: &Value) -> String {
    fn write(v: &Value, out: &mut String) {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                out.push('{');
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap_or_default());
                    out.push(':');
                    write(&m[*k], out);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, e) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(e, out);
                }
                out.push(']');
            }
            other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
        }
    }
    let mut s = String::new();
    write(v, &mut s);
    s
}

impl ReplayCache {
    /// Non-positive limits select defaults.
    pub fn new(max_entries: usize, max_bytes: usize, ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(Inner { entries: HashMap::new(), order: VecDeque::new(), bytes: 0 }),
            max_entries: if max_entries == 0 { DEFAULT_REPLAY_ENTRIES } else { max_entries },
            max_bytes: if max_bytes == 0 { DEFAULT_REPLAY_BYTES } else { max_bytes },
            ttl: if ttl.is_zero() { DEFAULT_REPLAY_TTL } else { ttl },
        }
    }

    fn prune_expired(g: &mut Inner, now: Instant) {
        let expired: Vec<String> = g.entries.iter().filter(|(_, e)| now >= e.expires).map(|(k, _)| k.clone()).collect();
        for k in expired {
            if let Some(e) = g.entries.remove(&k) {
                g.bytes -= e.size;
            }
            g.order.retain(|o| o != &k);
        }
    }

    pub fn put(&self, key: &str, data: &[u8]) {
        if data.len() + key.len() > self.max_bytes {
            return;
        }
        let mut g = self.inner.lock();
        let now = Instant::now();
        Self::prune_expired(&mut g, now);
        if let Some(old) = g.entries.remove(key) {
            g.bytes -= old.size;
            g.order.retain(|o| o != key);
        }
        let size = key.len() + data.len();
        g.entries.insert(key.to_string(), Entry { data: data.to_vec(), size, expires: now + self.ttl });
        g.order.push_back(key.to_string());
        g.bytes += size;
        while g.entries.len() > self.max_entries || g.bytes > self.max_bytes {
            let Some(k) = g.order.pop_front() else { break };
            if let Some(e) = g.entries.remove(&k) {
                g.bytes -= e.size;
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let mut g = self.inner.lock();
        Self::prune_expired(&mut g, Instant::now());
        let data = g.entries.get(key)?.data.clone();
        g.order.retain(|o| o != key);
        g.order.push_back(key.to_string());
        Some(data)
    }

    fn responses_key(call_id: &str, name: &str, args: &Map<String, Value>) -> String {
        if !call_id.trim().is_empty() {
            return format!("responses:id:{call_id}");
        }
        let mut h = Sha256::new();
        h.update(name.as_bytes());
        h.update([0u8]);
        h.update(canonical_json(&Value::Object(args.clone())).as_bytes());
        format!("responses:args:{}", hex::encode(h.finalize()))
    }

    pub fn store_responses(&self, call_id: &str, name: &str, args: &Map<String, Value>, call: &Value, prefix: &[Value]) {
        let sig = ResponsesReplaySig { call: call.clone(), prefix: prefix.to_vec() };
        if let Ok(blob) = serde_json::to_vec(&sig) {
            self.put(&Self::responses_key(call_id, name, args), &blob);
        }
    }

    pub fn lookup_responses(&self, call_id: &str, name: &str, args: &Map<String, Value>) -> Option<ResponsesReplaySig> {
        let b = self.get(&Self::responses_key(call_id, name, args))?;
        serde_json::from_slice(&b).ok()
    }

    pub fn store_thinking(&self, text: &str, sig: &str) {
        if text.is_empty() || sig.is_empty() {
            return;
        }
        self.put(&format!("thinking:{}", hex::encode(Sha256::digest(text.as_bytes()))), sig.as_bytes());
    }

    pub fn lookup_thinking(&self, text: &str) -> String {
        self.get(&format!("thinking:{}", hex::encode(Sha256::digest(text.as_bytes())))).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lru_and_byte_bounds() {
        let c = ReplayCache::new(2, 1024, Duration::from_secs(60));
        c.put("a", b"1");
        c.put("b", b"2");
        assert!(c.get("a").is_some()); // a is now most recent
        c.put("c", b"3");
        assert!(c.get("b").is_none());
        assert!(c.get("a").is_some() && c.get("c").is_some());
        c.put("huge", &[0u8; 2048]);
        assert!(c.get("huge").is_none());
    }

    #[test]
    fn ttl_expiry() {
        let c = ReplayCache::new(10, 1024, Duration::from_millis(5));
        c.store_thinking("t", "sig");
        assert_eq!(c.lookup_thinking("t"), "sig");
        std::thread::sleep(Duration::from_millis(15));
        assert_eq!(c.lookup_thinking("t"), "");
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn responses_key_ignores_arg_order() {
        let c = ReplayCache::new(10, 1 << 20, Duration::from_secs(60));
        let a: Map<String, Value> = serde_json::from_str(r#"{"b":1,"a":{"y":2,"x":1}}"#).unwrap();
        let b: Map<String, Value> = serde_json::from_str(r#"{"a":{"x":1,"y":2},"b":1}"#).unwrap();
        c.store_responses("", "fn", &a, &json!({"type":"function_call"}), &[json!({"type":"reasoning"})]);
        let got = c.lookup_responses("", "fn", &b).unwrap();
        assert_eq!(got.prefix.len(), 1);
    }
}
