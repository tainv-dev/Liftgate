//! Gemini GenerateContentRequest → Anthropic Messages request.

use super::anthropic::*;
use super::gemini::*;
use super::replay_cache::{DEFAULT_REPLAY_CACHE, ReplayCache};
use super::sanitize::sanitize_tool_pairs;
use crate::config::ModelConfig;
use anyhow::Result;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;

/// Customizes how a Gemini request maps to an upstream request.
#[derive(Clone, Default)]
pub struct TranslateOptions {
    pub model: ModelConfig,
    pub stream: bool,
    /// Non-empty overrides model/client effort (e.g. background guard → "minimal").
    pub effort_override: String,
    /// Inject ephemeral cache_control breakpoints / prompt_cache_key.
    pub prompt_cache: bool,
    /// True for background utility calls so they create no dead cache entries.
    pub skip_cache: bool,
    /// Optional cache key for OpenAI Responses / OpenAI endpoints.
    pub prompt_cache_key: String,
    /// Optional replay/signature cache; None uses the process-wide default.
    pub replay_cache: Option<Arc<ReplayCache>>,
}

impl TranslateOptions {
    pub fn cache(&self) -> &ReplayCache {
        match &self.replay_cache {
            Some(c) => c,
            None => &DEFAULT_REPLAY_CACHE,
        }
    }
}

pub fn gemini_to_anthropic(req: &GeminiRequest, opts: &TranslateOptions) -> Result<AnthropicRequest> {
    let mut out = AnthropicRequest { model: opts.model.id.clone(), stream: opts.stream, ..Default::default() };

    // 1. Max tokens
    let mut max_out = if opts.model.default_max_out > 0 { opts.model.default_max_out } else { 16384 };
    if let Some(gc) = &req.generation_config
        && gc.max_output_tokens > 0
    {
        max_out = gc.max_output_tokens;
    }
    if opts.model.max_tokens > 0 && max_out > opts.model.max_tokens {
        max_out = opts.model.max_tokens;
    }
    out.max_tokens = max_out;

    let use_cache = opts.prompt_cache && !opts.skip_cache;
    let replay = opts.cache();

    // 2. System instruction
    if let Some(sys) = req.effective_system() {
        let texts: Vec<&str> = sys.parts.iter().map(|p| p.text.as_str()).filter(|t| !t.trim().is_empty()).collect();
        if !texts.is_empty() {
            out.system = vec![AnthropicTextBlock { kind: "text".into(), text: texts.join("\n\n"), cache_control: if use_cache { AnthropicCacheControl::ephemeral() } else { None } }];
        }
    }

    // 3. Tools & tool choice (tool_choice only when tools are present)
    let mut tool_choice_none = false;
    let mut desired_choice: Option<AnthropicToolChoice> = None;
    if let Some(fcc) = req.tool_config.as_ref().and_then(|t| t.function_calling_config.as_ref()) {
        match fcc.mode.trim().to_uppercase().as_str() {
            "NONE" => tool_choice_none = true,
            "ANY" => {
                desired_choice = Some(if fcc.allowed_function_names.len() == 1 {
                    AnthropicToolChoice { kind: "tool".into(), name: fcc.allowed_function_names[0].clone() }
                } else {
                    AnthropicToolChoice { kind: "any".into(), name: String::new() }
                })
            }
            "AUTO" => desired_choice = Some(AnthropicToolChoice { kind: "auto".into(), name: String::new() }),
            _ => {}
        }
    }
    if opts.model.supports_tools && !tool_choice_none {
        for t in &req.tools {
            for f in &t.function_declarations {
                if f.name.trim().is_empty() {
                    continue;
                }
                out.tools.push(AnthropicTool { name: f.name.clone(), description: f.description.clone(), input_schema: object_schema(f.effective_parameters()), cache_control: None });
            }
        }
        if !out.tools.is_empty() {
            out.tool_choice = desired_choice;
            if use_cache {
                out.tools.last_mut().unwrap().cache_control = AnthropicCacheControl::ephemeral();
            }
        }
    }

    // 4. Messages: merge same-role turns, correlate tool_use ↔ tool_result IDs.
    let mut pending: HashMap<String, Vec<String>> = HashMap::new();
    let mut call_seq = 0usize;
    let mut messages: Vec<AnthropicMessage> = vec![];
    fn append_msg(messages: &mut Vec<AnthropicMessage>, role: &str, blk: Vec<AnthropicContentBlock>) {
        if blk.is_empty() {
            return;
        }
        if let Some(last) = messages.last_mut()
            && last.role == role
        {
            last.content.extend(blk);
            return;
        }
        messages.push(AnthropicMessage { role: role.into(), content: blk });
    }

    for (msg_idx, c) in req.contents.iter().enumerate() {
        let role = normalize_role(&c.role);
        let mut thinking_blocks: Vec<AnthropicContentBlock> = vec![];
        let mut blocks: Vec<AnthropicContentBlock> = vec![];
        let mut fr_blocks: Vec<AnthropicContentBlock> = vec![];
        let mut thought_text = String::new();
        let mut thought_sig = String::new();

        let flush_thought = |thought_text: &mut String, thought_sig: &mut String, thinking_blocks: &mut Vec<AnthropicContentBlock>| {
            if role == "assistant" && !thought_text.is_empty() {
                if thought_sig.is_empty() {
                    *thought_sig = replay.lookup_thinking(thought_text);
                }
                if !thought_sig.is_empty() {
                    thinking_blocks.push(AnthropicContentBlock { kind: "thinking".into(), thinking: thought_text.clone(), signature: thought_sig.clone(), ..Default::default() });
                }
            }
            thought_text.clear();
            thought_sig.clear();
        };

        for (part_idx, p) in c.parts.iter().enumerate() {
            if p.thought {
                if role == "assistant" {
                    thought_text.push_str(&p.text);
                    let sig = decode_anthropic_thought_signature(&p.thought_signature);
                    if !sig.is_empty() {
                        thought_sig = sig;
                    }
                }
                continue;
            }
            flush_thought(&mut thought_text, &mut thought_sig, &mut thinking_blocks);

            if let Some(fc) = &p.function_call {
                call_seq += 1;
                let mut call_id = fc.id.trim().to_string();
                if call_id.is_empty() {
                    call_id = deterministic_tool_id(msg_idx, part_idx, call_seq, &fc.name);
                }
                pending.entry(fc.name.clone()).or_default().push(call_id.clone());
                blocks.push(AnthropicContentBlock { kind: "tool_use".into(), id: call_id, name: fc.name.clone(), input: Some(Value::Object(fc.args.clone())), ..Default::default() });
            } else if let Some(fr) = &p.function_response {
                let mut call_id = fr.id.trim().to_string();
                if call_id.is_empty() {
                    let queue = pending.entry(fr.name.clone()).or_default();
                    if !queue.is_empty() {
                        call_id = queue.remove(0);
                    } else {
                        call_seq += 1;
                        call_id = deterministic_tool_id(msg_idx, part_idx, call_seq, &fr.name);
                    }
                }
                let is_err = fr.response.as_ref().is_some_and(|r| r.contains_key("error"));
                // Antigravity sometimes tags functionResponse turns role="model";
                // Anthropic requires tool_result inside a "user" message.
                fr_blocks.push(AnthropicContentBlock {
                    kind: "tool_result".into(),
                    tool_use_id: call_id,
                    content: Some(Value::String(serialize_tool_response(fr.response.as_ref()))),
                    is_error: is_err,
                    ..Default::default()
                });
            } else if let Some(d) = &p.inline_data {
                let mime = d.mime_type.trim();
                if is_mime_prefix(mime, "image/") || is_mime_prefix(mime, "video/") {
                    blocks.push(AnthropicContentBlock {
                        kind: if is_mime_prefix(mime, "image/") { "image" } else { "video" }.into(),
                        source: Some(AnthropicMediaSource { kind: "base64".into(), media_type: mime.into(), data: d.data.clone(), url: String::new() }),
                        ..Default::default()
                    });
                } else {
                    blocks.push(AnthropicContentBlock::text(format!("[Attached binary content: {mime} ({} base64 chars)]", d.data.len())));
                }
            } else if let Some(f) = &p.file_data {
                if is_mime_prefix(&f.mime_type, "image/") {
                    blocks.push(AnthropicContentBlock {
                        kind: "image".into(),
                        source: Some(AnthropicMediaSource { kind: "url".into(), media_type: f.mime_type.clone(), data: String::new(), url: f.file_uri.clone() }),
                        ..Default::default()
                    });
                } else {
                    blocks.push(AnthropicContentBlock::text(format!("[Referenced file: {} ({})]", f.file_uri, f.mime_type)));
                }
            } else if !p.text.is_empty() {
                blocks.push(AnthropicContentBlock::text(p.text.clone()));
            }
        }
        flush_thought(&mut thought_text, &mut thought_sig, &mut thinking_blocks);
        if !thinking_blocks.is_empty() {
            thinking_blocks.extend(blocks);
            blocks = thinking_blocks;
        }
        append_msg(&mut messages, role, blocks);
        append_msg(&mut messages, "user", fr_blocks);
    }

    if messages.is_empty() {
        messages.push(AnthropicMessage { role: "user".into(), content: vec![AnthropicContentBlock::text("Hello")] });
    }
    if messages[0].role != "user" {
        messages.insert(0, AnthropicMessage { role: "user".into(), content: vec![AnthropicContentBlock::text("Continue.")] });
    }
    let mut messages = sanitize_tool_pairs(messages);
    // Up to 2 sliding breakpoints on the last two user turns (≤4 total with system + tools).
    if use_cache {
        attach_tail_cache_control(&mut messages);
    }
    out.messages = messages;

    // 5. Sampling
    if let Some(gc) = &req.generation_config {
        if let Some(t) = gc.temperature {
            out.temperature = Some(t.clamp(0.0, 1.0));
        }
        out.top_p = gc.top_p;
        if gc.top_k.is_some_and(|k| k > 0) {
            out.top_k = gc.top_k;
        }
        out.stop_sequences = gc.stop_sequences.clone();
    }
    apply_thinking_config(&mut out, req, opts);
    // Many implementations forbid temperature != 1 with extended thinking.
    if out.thinking.as_ref().is_some_and(|t| t.kind == "enabled") {
        out.temperature = None;
    }
    Ok(out)
}

/// Normalized tool schema that always has `type: "object"` at the top level.
pub fn object_schema(params: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut schema = match params {
        Some(p) => normalize_json_schema(p),
        None => {
            let mut m = Map::new();
            m.insert("type".into(), "object".into());
            m.insert("properties".into(), Value::Object(Map::new()));
            m
        }
    };
    let is_obj = schema.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("object"));
    if !is_obj {
        schema.insert("type".into(), "object".into());
    }
    schema
}

/// Requested effort (override, then client thinkingConfig, then model default).
pub(crate) fn requested_effort(req: &GeminiRequest, opts: &TranslateOptions) -> (String, i64) {
    let mut effort = opts.effort_override.clone();
    let mut budget = 0;
    if effort.is_empty()
        && let Some(tc) = req.generation_config.as_ref().and_then(|g| g.thinking_config.as_ref())
    {
        if !tc.thinking_level.is_empty() {
            effort = tc.thinking_level.trim().to_lowercase();
        }
        if tc.thinking_budget > 0 {
            budget = tc.thinking_budget;
        }
    }
    if effort.is_empty() {
        effort = opts.model.thinking.default_level.clone();
    }
    if effort.is_empty() {
        effort = "high".into();
    }
    (effort, budget)
}

fn apply_thinking_config(out: &mut AnthropicRequest, req: &GeminiRequest, opts: &TranslateOptions) {
    if !opts.model.reasoning || opts.model.thinking.mode == "off" {
        return;
    }
    let mode = if opts.model.thinking.mode.is_empty() { "anthropic-adaptive" } else { opts.model.thinking.mode.as_str() };
    if opts.effort_override.eq_ignore_ascii_case("off") {
        out.thinking = AnthropicThinking::of("disabled");
        if out.max_tokens > 0 && out.max_tokens < 512 {
            out.max_tokens = 512;
        }
        return;
    }
    let (effort, req_budget) = requested_effort(req, opts);
    // Tiny forced-effort utility calls (e.g. titles): no thinking, keep headroom.
    if !opts.effort_override.is_empty() && out.max_tokens > 0 && out.max_tokens <= 256 {
        out.thinking = AnthropicThinking::of("disabled");
        out.max_tokens = out.max_tokens.max(512);
        return;
    }
    match mode {
        "anthropic-adaptive" => {
            let e = clamp_effort(&effort, &opts.model.thinking.efforts);
            out.thinking = AnthropicThinking::of("adaptive");
            if !e.is_empty() {
                out.output_config = Some(AnthropicOutputConfig { effort: e });
            }
        }
        "enabled" => {
            if out.max_tokens > 0 && out.max_tokens < 1025 {
                out.thinking = AnthropicThinking::of("disabled");
                return;
            }
            let mut budget = req_budget;
            if budget <= 0 {
                budget = opts.model.thinking.budget_tokens;
            }
            if budget <= 0 {
                budget = effort_to_budget(&effort);
            }
            if out.max_tokens > 0 && budget >= out.max_tokens {
                budget = (out.max_tokens / 2).max(1024).min(out.max_tokens - 1);
            }
            out.thinking = Some(AnthropicThinking { kind: "enabled".into(), budget_tokens: budget });
        }
        _ => {}
    }
}

fn effort_rank(e: &str) -> Option<i32> {
    Some(match e {
        "none" => 0,
        "minimal" => 1,
        "low" => 2,
        "medium" => 3,
        "high" => 4,
        "xhigh" => 5,
        "max" => 6,
        "ultra" => 7,
        "persistent" => 8,
        _ => return None,
    })
}

/// Picks `desired` if supported, else the nearest supported level by rank.
pub fn clamp_effort(desired: &str, supported: &[String]) -> String {
    let desired = desired.trim().to_lowercase();
    if supported.is_empty() {
        return desired;
    }
    if let Some(s) = supported.iter().find(|s| s.eq_ignore_ascii_case(&desired)) {
        return s.clone();
    }
    let Some(want) = effort_rank(&desired) else {
        return supported[supported.len() / 2].clone();
    };
    let mut best = &supported[0];
    let mut best_dist = i32::MAX;
    for s in supported {
        let d = (effort_rank(&s.to_lowercase()).unwrap_or(0) - want).abs();
        if d < best_dist {
            best_dist = d;
            best = s;
        }
    }
    best.clone()
}

pub fn effort_to_budget(effort: &str) -> i64 {
    match effort.to_lowercase().as_str() {
        "minimal" => 1024,
        "low" => 2048,
        "medium" => 8192,
        "high" => 16384,
        "xhigh" | "max" | "ultra" | "persistent" => 32768,
        _ => 8192,
    }
}

pub fn normalize_role(role: &str) -> &'static str {
    match role.trim().to_lowercase().as_str() {
        "model" | "assistant" => "assistant",
        _ => "user",
    }
}

pub fn deterministic_tool_id(msg_idx: usize, part_idx: usize, seq: usize, name: &str) -> String {
    let h = Sha256::digest(format!("{msg_idx}:{part_idx}:{seq}:{name}").as_bytes());
    format!("toolu_{}", hex::encode(&h[..8]))
}

pub fn serialize_tool_response(resp: Option<&Map<String, Value>>) -> String {
    let Some(resp) = resp else { return "{}".into() };
    if resp.len() == 1 {
        for k in ["output", "result"] {
            if let Some(Value::String(s)) = resp.get(k) {
                return s.clone();
            }
        }
    }
    serde_json::to_string(resp).unwrap_or_else(|_| "{}".into())
}

fn is_schema_int_keyword(k: &str) -> bool {
    matches!(k, "minItems" | "maxItems" | "minLength" | "maxLength" | "minProperties" | "maxProperties")
}

/// Converts Gemini uppercase schema types and string-encoded integer keywords
/// to standard JSON Schema, dropping `$schema`.
pub fn normalize_json_schema(input: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in input {
        if k == "$schema" {
            continue;
        }
        if k == "type"
            && let Value::String(s) = v
        {
            out.insert(k.clone(), Value::String(s.to_lowercase()));
            continue;
        }
        if is_schema_int_keyword(k)
            && let Value::String(s) = v
            && let Ok(n) = s.trim().parse::<i64>()
        {
            out.insert(k.clone(), Value::from(n));
            continue;
        }
        let nv = match v {
            Value::Object(m) => Value::Object(normalize_json_schema(m)),
            Value::Array(a) => Value::Array(a.iter().map(|e| if let Value::Object(m) = e { Value::Object(normalize_json_schema(m)) } else { e.clone() }).collect()),
            other => other.clone(),
        };
        out.insert(k.clone(), nv);
    }
    if out.get("type").and_then(Value::as_str) == Some("object") && !out.contains_key("properties") {
        out.insert("properties".into(), Value::Object(Map::new()));
    }
    out
}

/// Marks the last block of up to the last two user turns as ephemeral cache points.
fn attach_tail_cache_control(messages: &mut [AnthropicMessage]) {
    let mut placed = 0;
    for m in messages.iter_mut().rev() {
        if placed >= 2 {
            break;
        }
        if m.role == "user"
            && let Some(last) = m.content.last_mut()
        {
            last.cache_control = AnthropicCacheControl::ephemeral();
            placed += 1;
        }
    }
}
