//! Gemini ↔ OpenAI-compatible Chat Completions (/v1/chat/completions).

use super::anthropic::{UsageSnapshot, is_mime_prefix, truncate};
use super::gemini::*;
use super::sse::{SseEvent, StreamTranslator};
use super::translate_req::{TranslateOptions, deterministic_tool_id, normalize_json_schema, normalize_role, serialize_tool_response};
use super::translate_resp::{decode_tool_args, function_call_part, gemini_chunk, to_gemini_usage};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAIRequest {
    pub model: String,
    pub messages: Vec<OpenAIMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<OpenAITool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(skip_serializing_if = "is_false")]
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<OpenAIStreamOptions>,
    #[serde(skip_serializing_if = "is_zero")]
    pub max_completion_tokens: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OpenAIStreamOptions {
    pub include_usage: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAIMessage {
    /// system, user, assistant, tool.
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<OpenAIToolCall>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool_call_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAITool {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: OpenAIFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAIFunction {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAIToolCall {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "type", skip_serializing_if = "String::is_empty")]
    pub kind: String,
    pub function: OpenAIFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct OpenAIFunctionCall {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arguments: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIResponse {
    pub id: String,
    pub model: String,
    pub choices: Vec<OpenAIChoice>,
    pub usage: Option<OpenAIUsage>,
    pub error: Option<OpenAIError>,
}

/// Error object (unary body or mid-stream event). `code` may be string or number.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIError {
    pub message: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub code: Option<Value>,
}

impl std::fmt::Display for OpenAIError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = if self.message.trim().is_empty() { "unknown upstream error" } else { self.message.trim() };
        if self.kind.is_empty() { write!(f, "{msg}") } else { write!(f, "{}: {msg}", self.kind) }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIChoice {
    pub index: i64,
    pub message: Option<OpenAIRespMsg>,
    pub delta: Option<OpenAIRespMsg>,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIRespMsg {
    pub role: Option<String>,
    pub content: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning: Option<String>,
    pub tool_calls: Option<Vec<OpenAIToolCall>>,
}

impl OpenAIRespMsg {
    fn thought(&self) -> &str {
        match self.reasoning_content.as_deref() {
            Some(s) if !s.is_empty() => s,
            _ => self.reasoning.as_deref().unwrap_or(""),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIUsage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub prompt_tokens_details: Option<OpenAIPromptDetails>,
    /// DeepSeek's cache-hit counter.
    pub prompt_cache_hit_tokens: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OpenAIPromptDetails {
    pub cached_tokens: i64,
}

fn apply_openai_usage(usage: &mut UsageSnapshot, u: &OpenAIUsage) {
    usage.input_tokens = u.prompt_tokens;
    usage.output_tokens = u.completion_tokens;
    let cached = u.prompt_tokens_details.as_ref().map(|d| d.cached_tokens).unwrap_or(0);
    if cached > 0 {
        usage.cache_read_tokens = cached;
    } else if u.prompt_cache_hit_tokens > 0 {
        usage.cache_read_tokens = u.prompt_cache_hit_tokens;
    }
    if usage.cache_read_tokens > 0 && usage.input_tokens >= usage.cache_read_tokens {
        usage.input_tokens -= usage.cache_read_tokens;
    }
}

pub fn max_output_tokens(req: &GeminiRequest, opts: &TranslateOptions) -> i64 {
    let mut max_out = if opts.model.default_max_out > 0 { opts.model.default_max_out } else { 16384 };
    if let Some(gc) = &req.generation_config
        && gc.max_output_tokens > 0
    {
        max_out = gc.max_output_tokens;
    }
    if opts.model.max_tokens > 0 && max_out > opts.model.max_tokens {
        max_out = opts.model.max_tokens;
    }
    max_out
}

pub fn system_text(req: &GeminiRequest) -> Option<String> {
    let sys = req.effective_system()?;
    let texts: Vec<&str> = sys.parts.iter().map(|p| p.text.as_str()).filter(|t| !t.trim().is_empty()).collect();
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// Gemini request → OpenAI Chat Completions (text, images, tools, reasoning effort).
pub fn gemini_to_openai(req: &GeminiRequest, opts: &TranslateOptions) -> Result<OpenAIRequest> {
    let mut out = OpenAIRequest { model: opts.model.id.clone(), stream: opts.stream, max_completion_tokens: max_output_tokens(req, opts), ..Default::default() };
    if opts.stream {
        out.stream_options = Some(OpenAIStreamOptions { include_usage: true });
    }
    if let Some(sys) = system_text(req) {
        out.messages.push(OpenAIMessage { role: "system".into(), content: Some(Value::String(sys)), ..Default::default() });
    }

    let mut tool_choice_none = false;
    let mut desired_choice: Option<Value> = None;
    if let Some(fcc) = req.tool_config.as_ref().and_then(|t| t.function_calling_config.as_ref()) {
        match fcc.mode.trim().to_uppercase().as_str() {
            "NONE" => {
                tool_choice_none = true;
                desired_choice = Some("none".into());
            }
            "ANY" => desired_choice = Some(if fcc.allowed_function_names.len() == 1 { json!({"type": "function", "function": {"name": fcc.allowed_function_names[0]}}) } else { "required".into() }),
            "AUTO" => desired_choice = Some("auto".into()),
            _ => {}
        }
    }
    if opts.model.supports_tools && !tool_choice_none {
        for t in &req.tools {
            for f in &t.function_declarations {
                if f.name.trim().is_empty() {
                    continue;
                }
                let schema = match f.effective_parameters() {
                    Some(p) => normalize_json_schema(p),
                    None => serde_json::from_value(json!({"type": "object", "properties": {}})).unwrap(),
                };
                out.tools.push(OpenAITool { kind: "function".into(), function: OpenAIFunction { name: f.name.clone(), description: f.description.clone(), parameters: Some(schema) } });
            }
        }
    }
    if !out.tools.is_empty() {
        out.tool_choice = desired_choice;
    }

    let mut pending: HashMap<String, Vec<String>> = HashMap::new();
    let mut call_seq = 0usize;
    for (msg_idx, c) in req.contents.iter().enumerate() {
        let role = normalize_role(&c.role);
        let mut text_parts: Vec<String> = vec![];
        let mut multi_parts: Vec<Value> = vec![];
        let mut tool_calls: Vec<OpenAIToolCall> = vec![];
        let mut tool_msgs: Vec<OpenAIMessage> = vec![];
        let mut has_media = false;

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
                tool_calls.push(OpenAIToolCall {
                    index: None,
                    id: cid,
                    kind: "function".into(),
                    function: OpenAIFunctionCall { name: fc.name.clone(), arguments: serde_json::to_string(&fc.args).unwrap_or_else(|_| "{}".into()) },
                });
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
                tool_msgs.push(OpenAIMessage {
                    role: "tool".into(),
                    tool_call_id: cid,
                    name: fr.name.clone(),
                    content: Some(Value::String(serialize_tool_response(fr.response.as_ref()))),
                    ..Default::default()
                });
            } else if let Some(d) = &p.inline_data {
                if is_mime_prefix(&d.mime_type, "image/") {
                    has_media = true;
                    multi_parts.push(json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", d.mime_type, d.data)}}));
                } else {
                    let note = format!("[Attached inline media ({}, {} base64 bytes) — not supported by OpenAI-compatible text/image transport]", d.mime_type, d.data.len());
                    multi_parts.push(json!({"type": "text", "text": note}));
                    text_parts.push(note);
                }
            } else if let Some(f) = &p.file_data {
                if f.file_uri.trim().is_empty() {
                    continue;
                }
                if is_mime_prefix(&f.mime_type, "image/") {
                    has_media = true;
                    multi_parts.push(json!({"type": "image_url", "image_url": {"url": f.file_uri}}));
                } else {
                    let note = format!("[Attached file ({}): {}]", f.mime_type, f.file_uri);
                    multi_parts.push(json!({"type": "text", "text": note}));
                    text_parts.push(note);
                }
            } else if !p.text.is_empty() {
                text_parts.push(p.text.clone());
                multi_parts.push(json!({"type": "text", "text": p.text}));
            }
        }

        if !tool_calls.is_empty() {
            out.messages.push(OpenAIMessage { role: "assistant".into(), content: (!text_parts.is_empty()).then(|| Value::String(text_parts.join("\n"))), tool_calls, ..Default::default() });
        } else if has_media {
            out.messages.push(OpenAIMessage { role: role.into(), content: Some(Value::Array(multi_parts)), ..Default::default() });
        } else if !text_parts.is_empty() {
            out.messages.push(OpenAIMessage { role: role.into(), content: Some(Value::String(text_parts.join("\n"))), ..Default::default() });
        }
        out.messages.extend(tool_msgs);
    }
    out.messages = sanitize_openai_messages(std::mem::take(&mut out.messages));

    if let Some(gc) = &req.generation_config {
        out.temperature = gc.temperature;
        out.top_p = gc.top_p;
        out.stop = gc.stop_sequences.clone();
    }
    if opts.model.reasoning && !opts.model.thinking.mode.eq_ignore_ascii_case("off") {
        let mut effort = opts.effort_override.clone();
        if effort.is_empty()
            && let Some(tc) = req.generation_config.as_ref().and_then(|g| g.thinking_config.as_ref())
        {
            effort = tc.thinking_level.trim().to_lowercase();
        }
        if effort.is_empty() {
            effort = opts.model.thinking.default_level.clone();
        }
        if !effort.is_empty() && !effort.eq_ignore_ascii_case("off") {
            out.reasoning_effort = map_openai_effort(&effort).into();
        }
    }
    Ok(out)
}

pub fn map_openai_effort(effort: &str) -> &'static str {
    match effort.trim().to_lowercase().as_str() {
        "minimal" | "low" => "low",
        "medium" => "medium",
        _ => "high",
    }
}

/// Fails when a unary body carries an error object instead of a completion
/// (otherwise it would become an empty STOP answer).
pub fn validate_openai_unary(resp: &OpenAIResponse) -> Result<()> {
    match &resp.error {
        Some(e) => bail!("upstream openai error: {e}"),
        None => Ok(()),
    }
}

pub fn map_openai_finish_reason(reason: &str) -> &'static str {
    if reason == "length" { "MAX_TOKENS" } else { "STOP" }
}

pub fn openai_unary_to_gemini(resp: &OpenAIResponse, model_label: &str) -> (GeminiResponse, UsageSnapshot) {
    let mut usage = UsageSnapshot { response_id: resp.id.clone(), ..Default::default() };
    if let Some(u) = &resp.usage {
        apply_openai_usage(&mut usage, u);
    }
    let mut parts = vec![];
    let mut finish = "STOP";
    if let Some(ch) = resp.choices.first() {
        let fr = ch.finish_reason.clone().unwrap_or_default();
        finish = map_openai_finish_reason(&fr);
        usage.stop_reason = fr;
        if let Some(m) = &ch.message {
            if !m.thought().is_empty() {
                parts.push(GeminiPart { text: m.thought().into(), thought: true, ..Default::default() });
            }
            if let Some(c) = m.content.as_deref().filter(|c| !c.is_empty()) {
                parts.push(GeminiPart::text(c));
            }
            for tc in m.tool_calls.iter().flatten() {
                parts.push(function_call_part(&tc.id, &tc.function.name, decode_tool_args(&tc.function.arguments)));
            }
        }
    }
    (gemini_chunk(&resp.id, model_label, parts, finish, Some(to_gemini_usage(&usage))), usage)
}

#[derive(Default)]
struct AccTool {
    id: String,
    name: String,
    args: String,
}

/// OpenAI Chat Completions SSE → Gemini chunks.
pub struct OpenAIStreamTranslator {
    model_label: String,
    usage: UsageSnapshot,
    tools: BTreeMap<i64, AccTool>,
    finish_reason: String,
    saw_valid: bool,
    last_malformed: String,
    done: bool,
    emitted: bool,
}

impl OpenAIStreamTranslator {
    pub fn new(model_label: &str) -> Self {
        Self {
            model_label: model_label.into(),
            usage: UsageSnapshot::default(),
            tools: BTreeMap::new(),
            finish_reason: String::new(),
            saw_valid: false,
            last_malformed: String::new(),
            done: false,
            emitted: false,
        }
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
        let ev: OpenAIResponse = match crate::jsonutil::from_slice_lenient(payload.as_bytes()) {
            Ok(e) => e,
            Err(_) => {
                // Remember it: a stream with no valid chunk must fail, not STOP.
                self.last_malformed = payload.to_string();
                return Ok(());
            }
        };
        self.saw_valid = true;
        if let Some(e) = &ev.error {
            bail!("upstream openai stream error: {e}");
        }
        if !ev.id.is_empty() {
            self.usage.response_id = ev.id.clone();
        }
        if let Some(u) = &ev.usage {
            apply_openai_usage(&mut self.usage, u);
        }
        let Some(ch) = ev.choices.first() else { return Ok(()) };
        if let Some(fr) = ch.finish_reason.as_deref().filter(|f| !f.is_empty()) {
            self.finish_reason = fr.into();
            self.usage.stop_reason = fr.into();
        }
        let Some(d) = &ch.delta else { return Ok(()) };
        if !d.thought().is_empty() {
            self.emitted = true;
            out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![GeminiPart { text: d.thought().into(), thought: true, ..Default::default() }], "", None));
        }
        if let Some(c) = d.content.as_deref().filter(|c| !c.is_empty()) {
            self.emitted = true;
            out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![GeminiPart::text(c)], "", None));
        }
        for (i, tc) in d.tool_calls.iter().flatten().enumerate() {
            let at = self.tools.entry(tc.index.unwrap_or(i as i64)).or_default();
            if !tc.id.is_empty() {
                at.id = tc.id.clone();
            }
            if !tc.function.name.is_empty() {
                at.name = tc.function.name.clone();
            }
            at.args.push_str(&tc.function.arguments);
        }
        Ok(())
    }
}

impl StreamTranslator for OpenAIStreamTranslator {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Vec<GeminiResponse>> {
        let mut out = vec![];
        // Each data: line is an independent chunk for OpenAI-compatible servers.
        for line in ev.data.split('\n') {
            self.handle_payload(line, &mut out)?;
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<GeminiResponse>> {
        if !self.saw_valid {
            if !self.last_malformed.is_empty() {
                return Err(anyhow!("upstream openai stream contained no valid JSON chunks (last malformed payload: {})", truncate(&self.last_malformed, 200)));
            }
            bail!("upstream openai stream ended without any valid chunks");
        }
        let mut out = vec![];
        for (_, at) in std::mem::take(&mut self.tools) {
            if at.name.is_empty() {
                continue;
            }
            self.emitted = true;
            out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![function_call_part(&at.id, &at.name, decode_tool_args(&at.args))], "", None));
        }
        out.push(gemini_chunk(&self.usage.response_id, &self.model_label, vec![], map_openai_finish_reason(&self.finish_reason), Some(to_gemini_usage(&self.usage))));
        Ok(out)
    }

    fn usage(&self) -> UsageSnapshot {
        self.usage.clone()
    }
}

fn content_text(c: &Option<Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(v) => serde_json::to_string(v).unwrap_or_default(),
        None => "null".into(),
    }
}

/// Enforces tool-call pairing after compaction: every tool message must answer
/// the preceding assistant's tool_calls; dangling calls become prose.
pub fn sanitize_openai_messages(messages: Vec<OpenAIMessage>) -> Vec<OpenAIMessage> {
    let mut active: HashSet<String> = HashSet::new();
    let mut matched: HashSet<String> = HashSet::new();
    let mut valid = vec![false; messages.len()];
    for (i, m) in messages.iter().enumerate() {
        match m.role.as_str() {
            "assistant" => {
                active = m.tool_calls.iter().filter(|t| !t.id.is_empty()).map(|t| t.id.clone()).collect();
                valid[i] = true;
            }
            "tool" => {
                if !m.tool_call_id.is_empty() && active.contains(&m.tool_call_id) {
                    valid[i] = true;
                    matched.insert(m.tool_call_id.clone());
                }
            }
            _ => {
                active.clear();
                valid[i] = true;
            }
        }
    }
    let mut out = Vec::with_capacity(messages.len());
    for (i, mut m) in messages.into_iter().enumerate() {
        if m.role == "tool" && !valid[i] {
            out.push(OpenAIMessage { role: "user".into(), content: Some(Value::String(format!("[Earlier tool result]\n{}", truncate(&content_text(&m.content), 8000)))), ..Default::default() });
            continue;
        }
        if m.role == "assistant" && !m.tool_calls.is_empty() {
            let (kept, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut m.tool_calls).into_iter().partition(|tc| matched.contains(&tc.id));
            m.tool_calls = kept;
            if !dropped.is_empty() {
                let prefix = dropped.iter().map(|tc| format!("[Earlier tool call {}({})]", tc.function.name, truncate(&tc.function.arguments, 2000))).collect::<Vec<_>>().join("\n");
                match &m.content {
                    Some(Value::String(s)) if !s.trim().is_empty() => m.content = Some(Value::String(format!("{prefix}\n{s}"))),
                    None => m.content = Some(Value::String(prefix)),
                    _ => {}
                }
            }
            let empty = m.content.is_none() || matches!(&m.content, Some(Value::String(s)) if s.is_empty());
            if m.tool_calls.is_empty() && empty {
                continue;
            }
        }
        out.push(m);
    }
    out
}
