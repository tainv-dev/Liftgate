//! Gemini ↔ OpenAI Responses API (/v1/responses), including the ChatGPT
//! subscription (Codex backend) dialect.

use super::anthropic::{UsageSnapshot, is_mime_prefix};
use super::gemini::*;
use super::openai::{max_output_tokens, system_text};
use super::replay_cache::{ReplayCache, ResponsesReplaySig};
use super::sse::{SseEvent, StreamTranslator};
use super::translate_req::{TranslateOptions, deterministic_tool_id, normalize_json_schema, normalize_role, serialize_tool_response};
use super::translate_resp::{decode_tool_args, function_call_part, gemini_chunk, to_gemini_usage};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const RESPONSES_SIGNATURE_PREFIX: &str = "agy-openai-reasoning-v1:";

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ResponsesRequest {
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    pub input: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ResponsesTool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ResponsesReasoning>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<bool>,
    pub stream: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub max_output_tokens: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt_cache_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ResponsesReasoning {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ResponsesTool {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesObject {
    pub id: String,
    pub model: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_details: Option<ResponsesIncompleteInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ResponsesErrorInfo>,
    pub output: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<ResponsesUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesIncompleteInfo {
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesErrorInfo {
    pub code: Value,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesOutputItem {
    /// "message", "reasoning", "function_call".
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub role: String,
    pub call_id: String,
    pub name: String,
    pub arguments: String,
    pub encrypted_content: String,
    pub content: Vec<ResponsesOutputPart>,
    pub summary: Vec<ResponsesOutputPart>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesOutputPart {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub refusal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesUsage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub input_tokens_details: Option<ResponsesInputTokensDetail>,
    pub output_tokens_details: Option<ResponsesOutputTokensDetail>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesInputTokensDetail {
    pub cached_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesOutputTokensDetail {
    pub reasoning_tokens: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ResponsesStreamEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub delta: String,
    pub response: Option<ResponsesObject>,
    pub error: Option<ResponsesErrorInfo>,
}

#[derive(Clone, Default)]
pub struct ResponsesOptions {
    pub base: TranslateOptions,
    /// Enables prompt_cache_key and reasoning.encrypted_content.
    pub official_openai: bool,
    /// ChatGPT subscription: leading developer message, no max_output_tokens.
    pub subscription: bool,
    /// ChatGPT Codex backend: stream-only, typed message items, strict schema validation.
    pub codex_backend: bool,
}

fn input_part_type_for_role(role: &str) -> &'static str {
    if role == "assistant" { "output_text" } else { "input_text" }
}

fn message_item(kind: Option<&str>, role: &str, content: Value) -> Value {
    let mut m = Map::new();
    if let Some(k) = kind {
        m.insert("type".into(), k.into());
    }
    m.insert("role".into(), role.into());
    m.insert("content".into(), content);
    Value::Object(m)
}

pub fn gemini_to_responses(req: &GeminiRequest, opts: &ResponsesOptions) -> Result<ResponsesRequest> {
    let b = &opts.base;
    let cache = b.cache();
    let mut out = ResponsesRequest { model: b.model.id.clone(), store: Some(false), stream: b.stream || opts.codex_backend, ..Default::default() };
    if !opts.subscription && !opts.codex_backend {
        out.max_output_tokens = max_output_tokens(req, b);
    }
    let mut input: Vec<Value> = vec![];

    if let Some(joined) = system_text(req) {
        if opts.codex_backend {
            out.instructions = joined; // Codex requires non-empty instructions.
        } else if opts.subscription {
            input.push(message_item(None, "developer", Value::String(joined)));
        } else {
            out.instructions = joined;
        }
    }
    if opts.codex_backend && out.instructions.trim().is_empty() {
        out.instructions = "You are a helpful coding assistant.".into();
    }

    let mut tool_choice_none = false;
    let mut desired_choice: Option<Value> = None;
    if let Some(fcc) = req.tool_config.as_ref().and_then(|t| t.function_calling_config.as_ref()) {
        match fcc.mode.trim().to_uppercase().as_str() {
            "NONE" => {
                tool_choice_none = true;
                desired_choice = Some("none".into());
            }
            "ANY" => desired_choice = Some(if fcc.allowed_function_names.len() == 1 { json!({"type": "function", "name": fcc.allowed_function_names[0]}) } else { "required".into() }),
            "AUTO" => desired_choice = Some("auto".into()),
            _ => {}
        }
    }
    if b.model.supports_tools && !tool_choice_none {
        for t in &req.tools {
            for f in &t.function_declarations {
                if f.name.trim().is_empty() {
                    continue;
                }
                let mut schema = match f.effective_parameters() {
                    Some(p) => normalize_json_schema(p),
                    None => serde_json::from_value(json!({"type": "object", "properties": {}})).unwrap(),
                };
                if opts.codex_backend {
                    strip_unicode_property_patterns(&mut schema);
                }
                out.tools.push(ResponsesTool { kind: "function".into(), name: f.name.clone(), description: f.description.clone(), parameters: Some(schema), strict: Some(false) });
            }
        }
    }
    if !out.tools.is_empty() {
        out.tool_choice = desired_choice;
        if !opts.codex_backend {
            out.parallel_tool_calls = Some(false);
        }
    }

    let mut pending: HashMap<String, Vec<String>> = HashMap::new();
    let mut original_call_ids: HashMap<String, String> = HashMap::new();
    let mut call_seq = 0usize;

    for (msg_idx, c) in req.contents.iter().enumerate() {
        let mut role = normalize_role(&c.role);
        if opts.codex_backend && role == "system" {
            role = "developer";
        }
        let mut text_parts: Vec<String> = vec![];
        let mut multi_parts: Vec<Value> = vec![];
        let mut tool_outputs: Vec<Value> = vec![];
        let mut has_media = false;

        let flush = |input: &mut Vec<Value>, text_parts: &mut Vec<String>, multi_parts: &mut Vec<Value>, has_media: &mut bool| {
            let kind = opts.codex_backend.then_some("message");
            if *has_media && !multi_parts.is_empty() {
                input.push(message_item(kind, role, Value::Array(std::mem::take(multi_parts))));
            } else if !text_parts.is_empty() {
                let content = if opts.codex_backend {
                    Value::Array(text_parts.iter().map(|t| json!({"type": input_part_type_for_role(role), "text": t})).collect())
                } else {
                    Value::String(text_parts.join("\n"))
                };
                input.push(message_item(kind, role, content));
            }
            text_parts.clear();
            multi_parts.clear();
            *has_media = false;
        };

        for (part_idx, p) in c.parts.iter().enumerate() {
            if p.thought {
                continue;
            }
            if let Some(fc) = &p.function_call {
                call_seq += 1;
                let mut cid = fc.id.trim().to_string();
                if cid.is_empty() {
                    cid = deterministic_tool_id(msg_idx, part_idx, call_seq, &fc.name);
                }
                pending.entry(fc.name.clone()).or_default().push(cid.clone());

                let replay = decode_responses_replay_sig(&p.thought_signature).or_else(|| cache.lookup_responses(&fc.id, &fc.name, &fc.args));
                if let Some(replay) = replay {
                    // If the replayed prefix already has the assistant message, drop the buffered duplicate text.
                    if replay.prefix.iter().any(|v| v.get("type").and_then(Value::as_str) == Some("message")) {
                        text_parts.clear();
                        multi_parts.clear();
                        has_media = false;
                    } else {
                        flush(&mut input, &mut text_parts, &mut multi_parts, &mut has_media);
                    }
                    input.extend(replay.prefix.iter().filter(|v| v.is_object()).cloned());
                    if replay.call.is_object() {
                        if let Some(orig) = replay.call.get("call_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            original_call_ids.insert(cid.clone(), orig.to_string());
                        }
                        input.push(replay.call.clone());
                        continue;
                    }
                }
                flush(&mut input, &mut text_parts, &mut multi_parts, &mut has_media);
                input.push(json!({
                    "type": "function_call",
                    "call_id": cid,
                    "name": fc.name,
                    "arguments": serde_json::to_string(&fc.args).unwrap_or_else(|_| "{}".into()),
                }));
            } else if let Some(fr) = &p.function_response {
                let mut cid = fr.id.trim().to_string();
                if cid.is_empty() {
                    let q = pending.entry(fr.name.clone()).or_default();
                    if !q.is_empty() {
                        cid = q.remove(0);
                    } else {
                        call_seq += 1;
                        cid = deterministic_tool_id(msg_idx, part_idx, call_seq, &fr.name);
                    }
                }
                if let Some(orig) = original_call_ids.get(&cid) {
                    cid = orig.clone();
                }
                tool_outputs.push(json!({"type": "function_call_output", "call_id": cid, "output": serialize_tool_response(fr.response.as_ref())}));
            } else if let Some(d) = &p.inline_data {
                if is_mime_prefix(&d.mime_type, "image/") {
                    has_media = true;
                    multi_parts.push(json!({"type": "input_image", "image_url": format!("data:{};base64,{}", d.mime_type, d.data), "detail": "auto"}));
                } else {
                    let note = format!("[Attached inline media ({}, {} base64 bytes) — not supported by OpenAI Responses transport]", d.mime_type, d.data.len());
                    multi_parts.push(json!({"type": input_part_type_for_role(role), "text": note}));
                    text_parts.push(note);
                }
            } else if let Some(f) = &p.file_data {
                if f.file_uri.trim().is_empty() {
                    continue;
                }
                if is_mime_prefix(&f.mime_type, "image/") {
                    has_media = true;
                    multi_parts.push(json!({"type": "input_image", "image_url": f.file_uri, "detail": "auto"}));
                } else {
                    let note = format!("[Attached file ({}): {}]", f.mime_type, f.file_uri);
                    multi_parts.push(json!({"type": input_part_type_for_role(role), "text": note}));
                    text_parts.push(note);
                }
            } else if !p.text.is_empty() {
                text_parts.push(p.text.clone());
                multi_parts.push(json!({"type": input_part_type_for_role(role), "text": p.text}));
            }
        }
        flush(&mut input, &mut text_parts, &mut multi_parts, &mut has_media);
        input.extend(tool_outputs);
    }

    let mut input = sanitize_responses_input(input);
    if opts.codex_backend {
        input = sanitize_codex_replay_items(input);
    }
    if input.is_empty() {
        input.push(if opts.codex_backend { message_item(Some("message"), "user", json!([{"type": "input_text", "text": "Hello"}])) } else { message_item(None, "user", "Hello".into()) });
    }
    out.input = input;

    if !opts.subscription
        && !opts.codex_backend
        && let Some(gc) = &req.generation_config
    {
        out.temperature = gc.temperature;
        out.top_p = gc.top_p;
    }
    if b.model.reasoning && !b.model.thinking.mode.eq_ignore_ascii_case("off") {
        let mut effort = b.effort_override.clone();
        if effort.is_empty()
            && let Some(tc) = req.generation_config.as_ref().and_then(|g| g.thinking_config.as_ref())
        {
            effort = tc.thinking_level.trim().to_lowercase();
        }
        if effort.is_empty() {
            effort = b.model.thinking.default_level.clone();
        }
        if !effort.is_empty() && !effort.eq_ignore_ascii_case("off") {
            let mapped = map_responses_effort(&effort, &b.model.thinking.efforts);
            let summary = if opts.codex_backend && mapped != "none" { "auto".to_string() } else { String::new() };
            out.reasoning = Some(ResponsesReasoning { effort: mapped, summary });
        }
    }
    if opts.official_openai || opts.subscription || opts.codex_backend {
        if !out.tools.is_empty() || out.reasoning.is_some() {
            out.include = vec!["reasoning.encrypted_content".into()];
        }
        if b.prompt_cache && !b.skip_cache && !b.prompt_cache_key.is_empty() {
            out.prompt_cache_key = b.prompt_cache_key.clone();
        }
    }
    Ok(out)
}

fn is_codex_server_item_id(id: &str) -> bool {
    ["rs_", "fc_", "resp_", "msg_"].iter().any(|p| id.starts_with(p))
}

/// Drops item_reference items and strips server item IDs (rs_/fc_/resp_/msg_)
/// from replayed items: the Codex backend rejects foreign server IDs with 400.
fn sanitize_codex_replay_items(items: Vec<Value>) -> Vec<Value> {
    items
        .into_iter()
        .filter(|it| it.get("type").and_then(Value::as_str) != Some("item_reference"))
        .map(|mut it| {
            if let Value::Object(m) = &mut it
                && m.get("id").and_then(Value::as_str).is_some_and(is_codex_server_item_id)
            {
                m.remove("id");
            }
            it
        })
        .collect()
}

/// Removes `pattern` values using Unicode property escapes (\p{…}): the
/// Codex backend's regex validator rejects them.
pub fn strip_unicode_property_patterns(schema: &mut Map<String, Value>) {
    if schema.get("pattern").and_then(Value::as_str).is_some_and(|p| p.contains("\\p{") || p.contains("\\P{")) {
        schema.remove("pattern");
    }
    for v in schema.values_mut() {
        match v {
            Value::Object(m) => strip_unicode_property_patterns(m),
            Value::Array(a) => {
                for item in a.iter_mut() {
                    if let Value::Object(m) = item {
                        strip_unicode_property_patterns(m);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Strips orphaned function_call / function_call_output items so cancelled or
/// truncated turns never trigger HTTP 400.
fn sanitize_responses_input(items: Vec<Value>) -> Vec<Value> {
    let meta = |v: &Value| -> (String, String) { (v.get("type").and_then(Value::as_str).unwrap_or("").to_string(), v.get("call_id").and_then(Value::as_str).unwrap_or("").to_string()) };
    let mut has_output = HashSet::new();
    let mut has_call = HashSet::new();
    for it in &items {
        let (t, cid) = meta(it);
        if cid.is_empty() {
            continue;
        }
        if t == "function_call" {
            has_call.insert(cid);
        } else if t == "function_call_output" {
            has_output.insert(cid);
        }
    }
    items
        .into_iter()
        .filter(|it| {
            let (t, cid) = meta(it);
            !((t == "function_call" && !has_output.contains(&cid)) || (t == "function_call_output" && !has_call.contains(&cid)))
        })
        .collect()
}

/// Maps a Gemini/Antigravity effort onto the Responses scale. Levels the
/// model advertises are passed through so new levels work without a code
/// change, except the client modes "ultra" and "persistent".
pub fn map_responses_effort(effort: &str, supported: &[String]) -> String {
    let e = effort.trim().to_lowercase();
    let has = |x: &str| supported.iter().any(|s| s.eq_ignore_ascii_case(x));
    // "ultra" (max reasoning plus Codex's task delegation) and "persistent"
    // (Codex's long-running mode) are client modes the ChatGPT backend lists
    // but rejects as reasoning.effort (400 invalid_value): send the deepest
    // real effort instead.
    if e == "ultra" || e == "persistent" {
        return if has("max") { "max" } else { "xhigh" }.into();
    }
    if has(&e) {
        return e;
    }
    match e.as_str() {
        "none" => "none",
        "minimal" => "minimal",
        "low" => "low",
        "medium" => "medium",
        "xhigh" | "max" => "xhigh",
        _ => "high",
    }
    .into()
}

/// Decodes a legacy replay blob that older builds embedded in thoughtSignature.
fn decode_responses_replay_sig(sig: &str) -> Option<ResponsesReplaySig> {
    if is_placeholder_thought_signature(sig) {
        return None;
    }
    let raw = B64.decode(sig).ok()?;
    let s = String::from_utf8(raw).ok()?;
    let body = s.strip_prefix(RESPONSES_SIGNATURE_PREFIX)?;
    let out: ResponsesReplaySig = serde_json::from_str(body).ok()?;
    (!out.call.is_null()).then_some(out)
}

pub fn extract_responses_usage(resp: &ResponsesObject) -> UsageSnapshot {
    let mut u = UsageSnapshot { response_id: resp.id.clone(), stop_reason: resp.status.clone(), ..Default::default() };
    if let Some(us) = &resp.usage {
        u.input_tokens = us.input_tokens;
        u.output_tokens = us.output_tokens;
        if let Some(d) = &us.input_tokens_details {
            u.cache_read_tokens = d.cached_tokens;
            if u.input_tokens >= u.cache_read_tokens {
                u.input_tokens -= u.cache_read_tokens;
            }
        }
        if let Some(d) = &us.output_tokens_details {
            u.thought_tokens = d.reasoning_tokens;
        }
    }
    u
}

fn can_replay_responses_prefix(prefix: &[Value]) -> bool {
    prefix.iter().all(|raw| match serde_json::from_value::<ResponsesOutputItem>(crate::jsonutil::strip_nulls(raw.clone())) {
        Ok(item) => !(item.kind == "reasoning" && item.encrypted_content.trim().is_empty()),
        Err(_) => false,
    })
}

fn extract_completed_parts(resp: &ResponsesObject, official: bool, include_text: bool, cache: &ReplayCache) -> Result<(Vec<GeminiPart>, &'static str)> {
    let mut finish = "STOP";
    match resp.status.as_str() {
        "incomplete" => {
            let reason = resp.incomplete_details.as_ref().map(|d| d.reason.as_str()).unwrap_or("");
            finish = match reason {
                "max_output_tokens" => "MAX_TOKENS",
                "content_filter" => "SAFETY",
                other => bail!("responses incomplete: {other}"),
            };
        }
        "failed" => {
            let msg = resp.error.as_ref().map(|e| e.message.as_str()).filter(|m| !m.is_empty()).unwrap_or("responses request failed");
            bail!("{msg}");
        }
        _ => {}
    }
    let mut parts = vec![];
    let mut prefix: Vec<Value> = vec![];
    for raw in &resp.output {
        let Ok(item) = serde_json::from_value::<ResponsesOutputItem>(crate::jsonutil::strip_nulls(raw.clone())) else { continue };
        match item.kind.as_str() {
            "reasoning" => {
                if include_text {
                    for s in item.summary.iter().filter(|s| !s.text.is_empty()) {
                        parts.push(GeminiPart { text: s.text.clone(), thought: true, ..Default::default() });
                    }
                }
                if official || !item.encrypted_content.is_empty() {
                    prefix.push(raw.clone());
                }
            }
            "message" => {
                if include_text {
                    for c in &item.content {
                        if !c.text.is_empty() {
                            parts.push(GeminiPart::text(c.text.clone()));
                        } else if !c.refusal.is_empty() {
                            parts.push(GeminiPart::text(c.refusal.clone()));
                        }
                    }
                }
                prefix.push(raw.clone());
            }
            "function_call" => {
                let args = decode_tool_args(&item.arguments);
                if official && !prefix.is_empty() && can_replay_responses_prefix(&prefix) {
                    cache.store_responses(&item.call_id, &item.name, &args, raw, &prefix);
                }
                prefix.clear();
                parts.push(function_call_part(&item.call_id, &item.name, args));
            }
            _ => {}
        }
    }
    Ok((parts, finish))
}

pub fn responses_unary_to_gemini(resp: &ResponsesObject, model_label: &str, official: bool, cache: &ReplayCache) -> Result<(GeminiResponse, UsageSnapshot)> {
    let usage = extract_responses_usage(resp);
    let (parts, finish) = extract_completed_parts(resp, official, true, cache)?;
    Ok((gemini_chunk(&resp.id, model_label, parts, finish, Some(to_gemini_usage(&usage))), usage))
}

fn stream_error_message(ev: &ResponsesStreamEvent, default: &str) -> String {
    ev.response
        .as_ref()
        .and_then(|r| r.error.as_ref())
        .map(|e| e.message.clone())
        .filter(|m| !m.is_empty())
        .or_else(|| ev.error.as_ref().map(|e| e.message.clone()).filter(|m| !m.is_empty()))
        .unwrap_or_else(|| default.to_string())
}

/// Responses SSE → Gemini chunks.
pub struct ResponsesStreamTranslator {
    model_label: String,
    official: bool,
    cache: Option<Arc<ReplayCache>>,
    usage: UsageSnapshot,
    finish_reason: &'static str,
    saw_text_delta: bool,
    done: bool,
    emitted: bool,
}

impl ResponsesStreamTranslator {
    pub fn new(model_label: &str, official: bool, cache: Option<Arc<ReplayCache>>) -> Self {
        Self { model_label: model_label.into(), official, cache, usage: UsageSnapshot::default(), finish_reason: "STOP", saw_text_delta: false, done: false, emitted: false }
    }

    fn handle_payload(&mut self, payload: &str, out: &mut Vec<GeminiResponse>) -> Result<()> {
        let payload = payload.trim();
        if payload.is_empty() || self.done {
            return Ok(());
        }
        if payload == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let Ok(ev) = crate::jsonutil::from_slice_lenient::<ResponsesStreamEvent>(payload.as_bytes()) else { return Ok(()) };
        match ev.kind.as_str() {
            "response.created" => {
                if let Some(r) = ev.response.as_ref().filter(|r| !r.id.is_empty()) {
                    self.usage.response_id = r.id.clone();
                }
            }
            "response.output_text.delta" | "response.refusal.delta" if !ev.delta.is_empty() => {
                self.saw_text_delta = true;
                self.emitted = true;
                out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![GeminiPart::text(ev.delta)], "", None));
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" if !ev.delta.is_empty() => {
                self.emitted = true;
                out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![GeminiPart { text: ev.delta, thought: true, ..Default::default() }], "", None));
            }
            "response.completed" | "response.incomplete" => {
                if let Some(r) = &ev.response {
                    self.usage = extract_responses_usage(r);
                    let cache: &ReplayCache = match &self.cache {
                        Some(c) => c,
                        None => &super::replay_cache::DEFAULT_REPLAY_CACHE,
                    };
                    let (parts, fr) = extract_completed_parts(r, self.official, !self.saw_text_delta, cache)?;
                    self.finish_reason = fr;
                    if !parts.is_empty() {
                        self.emitted = true;
                        out.push(gemini_chunk(&self.usage.response_id, &self.model_label, parts, "", None));
                    }
                }
            }
            "response.failed" | "error" => bail!("{}", stream_error_message(&ev, "upstream responses stream error")),
            _ => {}
        }
        Ok(())
    }
}

impl StreamTranslator for ResponsesStreamTranslator {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Vec<GeminiResponse>> {
        let mut out = vec![];
        for line in ev.data.split('\n') {
            self.handle_payload(line, &mut out)?;
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<GeminiResponse>> {
        Ok(vec![gemini_chunk(&self.usage.response_id, &self.model_label, vec![], self.finish_reason, Some(to_gemini_usage(&self.usage)))])
    }

    fn usage(&self) -> UsageSnapshot {
        self.usage.clone()
    }
}

/// Drains a Codex-backend SSE stream (mandatory even for unary requests) into
/// one ResponsesObject, synthesizing a message from text deltas if needed.
pub fn collect_responses_sse(body: &[u8]) -> Result<ResponsesObject> {
    let mut parser = super::sse::SseParser::new();
    let mut events = parser.feed(body)?;
    events.extend(parser.finish());
    let (mut response_id, mut model) = (String::new(), String::new());
    let mut completed: Option<ResponsesObject> = None;
    let (mut text, mut refusal) = (String::new(), String::new());
    'outer: for sse in events {
        for line in sse.data.split('\n') {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line == "[DONE]" {
                break 'outer;
            }
            let Ok(ev) = crate::jsonutil::from_slice_lenient::<ResponsesStreamEvent>(line.as_bytes()) else { continue };
            match ev.kind.as_str() {
                "response.created" | "response.in_progress" => {
                    if let Some(r) = &ev.response {
                        if !r.id.is_empty() {
                            response_id = r.id.clone();
                        }
                        if !r.model.is_empty() {
                            model = r.model.clone();
                        }
                    }
                }
                "response.output_text.delta" => text.push_str(&ev.delta),
                "response.refusal.delta" => refusal.push_str(&ev.delta),
                "response.completed" | "response.incomplete" => {
                    if ev.response.is_some() {
                        completed = ev.response;
                    }
                }
                "response.failed" | "error" => return Err(anyhow!("{}", stream_error_message(&ev, "upstream Codex stream error"))),
                _ => {}
            }
        }
    }
    if let Some(c) = completed {
        return Ok(c);
    }
    if text.is_empty() && refusal.is_empty() {
        bail!("upstream Codex stream ended without response.completed");
    }
    let part = if !refusal.is_empty() { json!({"type": "refusal", "refusal": refusal}) } else { json!({"type": "output_text", "text": text}) };
    Ok(ResponsesObject { id: response_id, model, status: "completed".into(), output: vec![json!({"type": "message", "role": "assistant", "content": [part]})], ..Default::default() })
}
