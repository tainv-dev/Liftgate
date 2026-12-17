//! Repairs translated histories so upstreams accept them after Antigravity's
//! context compaction (orphaned tool_use / tool_result, leaked tool markup).

use super::anthropic::{AnthropicContentBlock, AnthropicMessage, truncate};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

/// Enforces Anthropic tool pairing:
/// - a tool_result is kept only if the preceding assistant message has the
///   matching tool_use; otherwise it becomes text;
/// - a tool_use is kept only if the next user message has its tool_result;
/// - kept tool_result blocks move to the front of their user message.
pub fn sanitize_tool_pairs(messages: Vec<AnthropicMessage>) -> Vec<AnthropicMessage> {
    let mut messages = neutralize_degraded_tool_calls(messages);
    for i in 0..messages.len() {
        if messages[i].role != "assistant" {
            continue;
        }
        let next_results: HashSet<String> = match messages.get(i + 1) {
            Some(n) if n.role == "user" => n.content.iter().filter(|b| b.kind == "tool_result").map(|b| b.tool_use_id.clone()).collect(),
            _ => HashSet::new(),
        };
        for b in messages[i].content.iter_mut() {
            if b.kind == "tool_use" && !next_results.contains(&b.id) {
                *b = tool_use_as_text(b);
            }
        }
    }
    for i in 0..messages.len() {
        if messages[i].role != "user" {
            for b in messages[i].content.iter_mut() {
                if b.kind == "tool_result" {
                    *b = tool_result_as_text(b);
                }
            }
            continue;
        }
        let prev_uses: HashSet<String> =
            if i > 0 && messages[i - 1].role == "assistant" { messages[i - 1].content.iter().filter(|b| b.kind == "tool_use").map(|b| b.id.clone()).collect() } else { HashSet::new() };
        let content = std::mem::take(&mut messages[i].content);
        let (mut results, mut others) = (vec![], vec![]);
        for b in content {
            if b.kind == "tool_result" && prev_uses.contains(&b.tool_use_id) {
                results.push(b);
            } else if b.kind == "tool_result" {
                others.push(tool_result_as_text(&b));
            } else {
                others.push(b);
            }
        }
        results.extend(others);
        messages[i].content = results;
    }
    messages
}

fn value_text(v: &Option<Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
        None => "null".into(),
    }
}

pub fn tool_use_as_text(b: &AnthropicContentBlock) -> AnthropicContentBlock {
    let args = value_text(&b.input);
    AnthropicContentBlock::text(format!("[Earlier tool call {}({})]", b.name, truncate(&args, 2000)))
}

pub fn tool_result_as_text(b: &AnthropicContentBlock) -> AnthropicContentBlock {
    let content = value_text(&b.content);
    AnthropicContentBlock::text(format!("[Earlier tool result]\n{}", truncate(&content, 8000)))
}

static LEAKED_TOOL_MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\|fim_[a-z_]+\|>|<parameter=|</function>|<function=").unwrap());
static LEAKED_TOOL_MARKUP_STRIP: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [r"<\|fim_[a-z_]+\|>", r"<parameter=[^>]*>[\s\S]*?</parameter>", r"<parameter=[^>]*>", r"</parameter>", r"</?function[^>]*>", r"</?tool_call[^>]*>"]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
});

pub fn strip_leaked_tool_markup(text: &str) -> String {
    let mut t = text.to_string();
    for re in LEAKED_TOOL_MARKUP_STRIP.iter() {
        t = re.replace_all(&t, "").into_owned();
    }
    t.trim().to_string()
}

fn is_empty_tool_input(v: &Option<Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Object(m)) => m.is_empty(),
        _ => false,
    }
}

fn is_validation_error(b: &AnthropicContentBlock) -> bool {
    if b.is_error {
        return true;
    }
    let s = value_text(&b.content);
    ["invalid arguments", "expected a JSON object", "got null", "invalid tool call", "missing required"].iter().any(|f| s.contains(f))
}

/// Removes self-reinforcing failure patterns from replayed history: leaked
/// XML/fim tool markup in assistant text, and empty-arg tool calls whose
/// result was a validation error (the model would otherwise copy them).
pub fn neutralize_degraded_tool_calls(messages: Vec<AnthropicMessage>) -> Vec<AnthropicMessage> {
    let mut messages: Vec<AnthropicMessage> = messages
        .into_iter()
        .map(|mut m| {
            if m.role == "assistant" {
                m.content = m
                    .content
                    .into_iter()
                    .filter_map(|mut b| {
                        if b.kind == "text" && LEAKED_TOOL_MARKUP.is_match(&b.text) {
                            let clean = strip_leaked_tool_markup(&b.text);
                            if clean.trim().is_empty() {
                                return None;
                            }
                            b.text = clean;
                        }
                        Some(b)
                    })
                    .collect();
            }
            m
        })
        .filter(|m| !m.content.is_empty())
        .collect();

    for i in 0..messages.len() {
        if messages[i].role != "assistant" || i + 1 >= messages.len() || messages[i + 1].role != "user" {
            continue;
        }
        let err_results: HashSet<String> = messages[i + 1].content.iter().filter(|b| b.kind == "tool_result" && is_validation_error(b)).map(|b| b.tool_use_id.clone()).collect();
        if err_results.is_empty() {
            continue;
        }
        let mut neutralized = HashSet::new();
        for b in messages[i].content.iter_mut() {
            if b.kind == "tool_use" && is_empty_tool_input(&b.input) && err_results.contains(&b.id) {
                neutralized.insert(b.id.clone());
                *b = tool_use_as_text(b);
            }
        }
        if neutralized.is_empty() {
            continue;
        }
        for b in messages[i + 1].content.iter_mut() {
            if b.kind == "tool_result" && neutralized.contains(&b.tool_use_id) {
                *b = tool_result_as_text(b);
            }
        }
    }
    messages
}
