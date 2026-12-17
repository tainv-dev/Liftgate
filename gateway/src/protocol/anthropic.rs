//! Anthropic Messages wire types and request signal extraction.

use super::gemini::GeminiRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicRequest {
    pub model: String,
    pub max_tokens: i64,
    #[serde(skip_serializing_if = "is_false")]
    pub stream: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub system: Vec<AnthropicTextBlock>,
    pub messages: Vec<AnthropicMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<AnthropicTool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<AnthropicToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<AnthropicThinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_config: Option<AnthropicOutputConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicCacheControl {
    /// "ephemeral".
    #[serde(rename = "type")]
    pub kind: String,
}

impl AnthropicCacheControl {
    pub fn ephemeral() -> Option<Self> {
        Some(Self { kind: "ephemeral".into() })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicTextBlock {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<AnthropicCacheControl>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicMessage {
    /// "user" or "assistant".
    pub role: String,
    pub content: Vec<AnthropicContentBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicContentBlock {
    /// text, thinking, redacted_thinking, image, video, tool_use, tool_result.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thinking: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<AnthropicMediaSource>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool_use_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(skip_serializing_if = "is_false")]
    pub is_error: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<AnthropicCacheControl>,
}

impl AnthropicContentBlock {
    pub fn text(t: impl Into<String>) -> Self {
        Self { kind: "text".into(), text: t.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicMediaSource {
    /// "base64" or "url".
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub media_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub data: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicTool {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub input_schema: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<AnthropicCacheControl>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicToolChoice {
    /// "auto", "any", "tool".
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicThinking {
    /// "adaptive", "enabled", "disabled".
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub budget_tokens: i64,
}

impl AnthropicThinking {
    pub fn of(kind: &str) -> Option<Self> {
        Some(Self { kind: kind.into(), budget_tokens: 0 })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicOutputConfig {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicResponse {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub role: String,
    pub model: String,
    pub content: Vec<AnthropicContentBlock>,
    pub stop_reason: String,
    pub usage: AnthropicUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct AnthropicUsage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_input_tokens: i64,
    pub cache_read_input_tokens: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AnthropicStreamEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub index: i64,
    pub message: Option<AnthropicResponse>,
    pub content_block: Option<AnthropicContentBlock>,
    pub delta: Option<AnthropicDelta>,
    pub usage: Option<AnthropicUsage>,
    pub error: Option<AnthropicApiError>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AnthropicDelta {
    /// text_delta, thinking_delta, signature_delta, input_json_delta.
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
    pub thinking: String,
    pub signature: String,
    pub partial_json: String,
    pub stop_reason: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AnthropicApiError {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
}

/// Normalized token accounting for telemetry and Gemini usageMetadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageSnapshot {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cache_read_tokens: i64,
    pub thought_tokens: i64,
    pub stop_reason: String,
    pub response_id: String,
}

/// Lightweight routing signals (no body retained).
#[derive(Debug, Clone, Default)]
pub struct RequestSignals {
    pub has_image: bool,
    pub has_video: bool,
    pub has_tools: bool,
    pub approx_input_tokens: i64,
    pub system_preview: String,
    pub last_user_preview: String,
}

pub fn extract_request_signals(req: &GeminiRequest) -> RequestSignals {
    let mut sig = RequestSignals { has_tools: req.tools.iter().any(|t| !t.function_declarations.is_empty()), ..Default::default() };
    let mut total_chars = 0usize;
    if let Some(sys) = req.effective_system() {
        for p in &sys.parts {
            total_chars += p.text.len();
            if sig.system_preview.is_empty() && !p.text.is_empty() {
                sig.system_preview = truncate(&p.text, 300).to_string();
            }
        }
    }
    for c in &req.contents {
        for p in &c.parts {
            total_chars += p.text.len();
            for mime in [p.inline_data.as_ref().map(|d| d.mime_type.as_str()), p.file_data.as_ref().map(|d| d.mime_type.as_str())].into_iter().flatten() {
                if is_mime_prefix(mime, "image/") {
                    sig.has_image = true;
                } else if is_mime_prefix(mime, "video/") {
                    sig.has_video = true;
                }
            }
            if let Some(fc) = &p.function_call {
                total_chars += serde_json::to_string(fc).map(|s| s.len()).unwrap_or(0);
            }
            if let Some(fr) = &p.function_response {
                total_chars += serde_json::to_string(fr).map(|s| s.len()).unwrap_or(0);
            }
            if (c.role.is_empty() || c.role == "user") && !p.text.is_empty() {
                sig.last_user_preview = truncate(&p.text, 300).to_string();
            }
        }
    }
    if total_chars > 0 {
        sig.approx_input_tokens = (total_chars as i64 / 4).max(1);
    }
    sig
}

/// Truncates to at most `max_len` bytes on a UTF-8 boundary.
pub fn truncate(s: &str, max_len: usize) -> &str {
    if s.len() <= max_len {
        return s;
    }
    let mut cut = max_len;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

/// Case-insensitive MIME prefix check.
pub fn is_mime_prefix(mime: &str, prefix: &str) -> bool {
    mime.len() >= prefix.len() && mime.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}
