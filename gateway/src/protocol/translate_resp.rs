//! Anthropic Messages responses (unary and SSE) → Gemini responses.

use super::anthropic::*;
use super::gemini::*;
use super::replay_cache::{DEFAULT_REPLAY_CACHE, ReplayCache};
use super::sse::{SseEvent, StreamTranslator};
use anyhow::{Result, bail};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Builds a single-candidate Gemini chunk.
pub fn gemini_chunk(response_id: &str, model_label: &str, parts: Vec<GeminiPart>, finish: &str, usage: Option<GeminiUsageMetadata>) -> GeminiResponse {
    GeminiResponse {
        response_id: response_id.into(),
        model_version: model_label.into(),
        candidates: vec![GeminiCandidate { content: Some(GeminiContent { role: "model".into(), parts }), finish_reason: finish.into(), index: 0 }],
        usage_metadata: usage,
    }
}

/// A functionCall part carrying the base64 placeholder signature.
pub fn function_call_part(id: &str, name: &str, args: Map<String, Value>) -> GeminiPart {
    GeminiPart { thought_signature: PLACEHOLDER_THOUGHT_SIGNATURE.into(), function_call: Some(GeminiFunctionCall { id: id.into(), name: name.into(), args }), ..Default::default() }
}

/// Parses tool-call argument JSON into an object. Upstreams occasionally emit
/// `null` or malformed JSON; Antigravity rejects `args: null` outright, so a
/// degraded call always becomes `{}` (a recoverable missing-field error).
pub fn decode_tool_args(raw: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(raw.trim()) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

pub fn map_stop_reason(reason: &str) -> &'static str {
    match reason {
        "max_tokens" => "MAX_TOKENS",
        _ => "STOP",
    }
}

pub fn to_gemini_usage(u: &UsageSnapshot) -> GeminiUsageMetadata {
    let prompt = u.input_tokens + u.cache_creation_tokens + u.cache_read_tokens;
    GeminiUsageMetadata {
        prompt_token_count: prompt,
        candidates_token_count: u.output_tokens,
        total_token_count: prompt + u.output_tokens,
        cached_content_token_count: u.cache_read_tokens,
        thoughts_token_count: u.thought_tokens,
    }
}

fn cache_or_default(c: &Option<Arc<ReplayCache>>) -> &ReplayCache {
    match c {
        Some(c) => c,
        None => &DEFAULT_REPLAY_CACHE,
    }
}

/// Complete Anthropic response → Gemini response + usage.
pub fn anthropic_unary_to_gemini(resp: &AnthropicResponse, model_label: &str, cache: Option<&ReplayCache>) -> (GeminiResponse, UsageSnapshot) {
    let cache = cache.unwrap_or(&DEFAULT_REPLAY_CACHE);
    let usage = UsageSnapshot {
        input_tokens: resp.usage.input_tokens,
        output_tokens: resp.usage.output_tokens,
        cache_creation_tokens: resp.usage.cache_creation_input_tokens,
        cache_read_tokens: resp.usage.cache_read_input_tokens,
        stop_reason: resp.stop_reason.clone(),
        response_id: resp.id.clone(),
        ..Default::default()
    };
    let mut parts = vec![];
    for b in &resp.content {
        match b.kind.as_str() {
            "thinking" if !b.thinking.is_empty() => {
                cache.store_thinking(&b.thinking, &b.signature);
                parts.push(GeminiPart { text: b.thinking.clone(), thought: true, ..Default::default() });
            }
            "text" if !b.text.is_empty() => parts.push(GeminiPart::text(b.text.clone())),
            "tool_use" => {
                let args = match &b.input {
                    Some(Value::Object(m)) => m.clone(),
                    _ => Map::new(),
                };
                parts.push(function_call_part(&b.id, &b.name, args));
            }
            _ => {}
        }
    }
    let out = gemini_chunk(&resp.id, model_label, parts, map_stop_reason(&resp.stop_reason), Some(to_gemini_usage(&usage)));
    (out, usage)
}

struct ActiveTool {
    id: String,
    name: String,
    initial_args: Map<String, Value>,
    buf: String,
}

/// Anthropic SSE → Gemini chunks: text, thinking (+ signatures into the replay
/// cache), buffered tool_use JSON, final usage.
pub struct AnthropicStreamTranslator {
    model_label: String,
    cache: Option<Arc<ReplayCache>>,
    usage: UsageSnapshot,
    active_tools: BTreeMap<i64, ActiveTool>,
    thinking_sigs: BTreeMap<i64, String>,
    thinking_text: BTreeMap<i64, String>,
    sent_stop: bool,
    emitted: bool,
}

impl AnthropicStreamTranslator {
    pub fn new(model_label: &str, cache: Option<Arc<ReplayCache>>) -> Self {
        Self {
            model_label: model_label.into(),
            cache,
            usage: UsageSnapshot::default(),
            active_tools: BTreeMap::new(),
            thinking_sigs: BTreeMap::new(),
            thinking_text: BTreeMap::new(),
            sent_stop: false,
            emitted: false,
        }
    }

    fn chunk(&mut self, parts: Vec<GeminiPart>) -> GeminiResponse {
        self.emitted = true;
        gemini_chunk(&self.usage.response_id, &self.model_label, parts, "", None)
    }

    fn tool_chunk(&mut self, t: ActiveTool) -> GeminiResponse {
        let mut args = decode_tool_args(&t.buf);
        if args.is_empty() && !t.initial_args.is_empty() {
            args = t.initial_args;
        }
        self.chunk(vec![function_call_part(&t.id, &t.name, args)])
    }

    fn stop_chunk(&self) -> GeminiResponse {
        gemini_chunk(&self.usage.response_id, &self.model_label, vec![], map_stop_reason(&self.usage.stop_reason), Some(to_gemini_usage(&self.usage)))
    }

    fn store_sig(&mut self, idx: i64) {
        if let Some(sig) = self.thinking_sigs.remove(&idx)
            && let Some(text) = self.thinking_text.remove(&idx)
        {
            cache_or_default(&self.cache).store_thinking(&text, &sig);
        }
    }
}

impl StreamTranslator for AnthropicStreamTranslator {
    fn on_event(&mut self, sse: &SseEvent) -> Result<Vec<GeminiResponse>> {
        if sse.data.is_empty() || sse.data == "[DONE]" {
            return Ok(vec![]);
        }
        let Ok(ev) = crate::jsonutil::from_slice_lenient::<AnthropicStreamEvent>(sse.data.as_bytes()) else {
            return Ok(vec![]); // malformed keepalive
        };
        let kind = if ev.kind.is_empty() { sse.event.clone() } else { ev.kind.clone() };
        match kind.as_str() {
            "error" => match ev.error {
                Some(e) => bail!("upstream anthropic stream error ({}): {}", e.kind, e.message),
                None => bail!("upstream anthropic stream error"),
            },
            "message_start" => {
                if let Some(m) = ev.message {
                    self.usage.response_id = m.id;
                    self.usage.input_tokens = m.usage.input_tokens;
                    self.usage.cache_creation_tokens = m.usage.cache_creation_input_tokens;
                    self.usage.cache_read_tokens = m.usage.cache_read_input_tokens;
                    if m.usage.output_tokens > 0 {
                        self.usage.output_tokens = m.usage.output_tokens;
                    }
                }
            }
            "content_block_start" => {
                if let Some(cb) = ev.content_block {
                    if cb.kind == "tool_use" {
                        let initial_args = match cb.input {
                            Some(Value::Object(m)) => m,
                            _ => Map::new(),
                        };
                        self.active_tools.insert(ev.index, ActiveTool { id: cb.id, name: cb.name, initial_args, buf: String::new() });
                    } else if cb.kind == "text" && !cb.text.is_empty() {
                        return Ok(vec![self.chunk(vec![GeminiPart::text(cb.text)])]);
                    }
                }
            }
            "content_block_delta" => {
                let Some(d) = ev.delta else { return Ok(vec![]) };
                match d.kind.as_str() {
                    "text_delta" if !d.text.is_empty() => return Ok(vec![self.chunk(vec![GeminiPart::text(d.text)])]),
                    "thinking_delta" if !d.thinking.is_empty() => {
                        self.thinking_text.entry(ev.index).or_default().push_str(&d.thinking);
                        return Ok(vec![self.chunk(vec![GeminiPart { text: d.thinking, thought: true, ..Default::default() }])]);
                    }
                    "signature_delta" if !d.signature.is_empty() => {
                        self.thinking_sigs.entry(ev.index).or_default().push_str(&d.signature);
                    }
                    "input_json_delta" => {
                        if let Some(t) = self.active_tools.get_mut(&ev.index) {
                            t.buf.push_str(&d.partial_json);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                self.store_sig(ev.index);
                if let Some(t) = self.active_tools.remove(&ev.index) {
                    return Ok(vec![self.tool_chunk(t)]);
                }
            }
            "message_delta" => {
                if let Some(d) = &ev.delta
                    && !d.stop_reason.is_empty()
                {
                    self.usage.stop_reason = d.stop_reason.clone();
                }
                if let Some(u) = ev.usage {
                    if u.output_tokens > 0 {
                        self.usage.output_tokens = u.output_tokens;
                    }
                    if u.input_tokens > 0 {
                        self.usage.input_tokens = u.input_tokens;
                    }
                    if u.cache_read_input_tokens > 0 {
                        self.usage.cache_read_tokens = u.cache_read_input_tokens;
                    }
                    if u.cache_creation_input_tokens > 0 {
                        self.usage.cache_creation_tokens = u.cache_creation_input_tokens;
                    }
                }
            }
            "message_stop" => {
                self.sent_stop = true;
                return Ok(vec![self.stop_chunk()]);
            }
            _ => {}
        }
        Ok(vec![])
    }

    fn finish(&mut self) -> Result<Vec<GeminiResponse>> {
        if self.sent_stop {
            return Ok(vec![]);
        }
        let idxs: Vec<i64> = self.thinking_sigs.keys().copied().collect();
        for i in idxs {
            self.store_sig(i);
        }
        let mut out = vec![];
        for (_, t) in std::mem::take(&mut self.active_tools) {
            out.push(self.tool_chunk(t));
        }
        out.push(self.stop_chunk());
        self.sent_stop = true;
        Ok(out)
    }

    fn usage(&self) -> UsageSnapshot {
        self.usage.clone()
    }
}
