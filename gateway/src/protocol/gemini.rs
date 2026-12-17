//! Gemini v1beta wire types and thought-signature helpers.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const RAW_PLACEHOLDER_THOUGHT_SIGNATURE: &str = "skip_thought_signature_validator";
const ANTHROPIC_THOUGHT_SIGNATURE_PREFIX: &str = "agy-anthropic-sig-v1:";
const RAW_THOUGHT_SIGNATURE_PREFIX: &str = "agy-raw-sig-v1:";

/// Standard-base64 of "skip_thought_signature_validator". Gemini protobuf
/// clients unmarshal Part.thoughtSignature into bytes, so every emitted
/// thoughtSignature must be valid standard base64.
pub const PLACEHOLDER_THOUGHT_SIGNATURE: &str = "c2tpcF90aG91Z2h0X3NpZ25hdHVyZV92YWxpZGF0b3I=";

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Empty or the synthetic placeholder (base64 or raw form).
pub fn is_placeholder_thought_signature(sig: &str) -> bool {
    let s = sig.trim();
    s.is_empty() || s == PLACEHOLDER_THOUGHT_SIGNATURE || s == RAW_PLACEHOLDER_THOUGHT_SIGNATURE
}

/// Signatures encoded by this bridge (never valid native Gemini signatures).
pub fn is_liftgate_synthetic_thought_signature(sig: &str) -> bool {
    let Ok(decoded) = B64.decode(sig.trim()) else { return false };
    let s = String::from_utf8_lossy(&decoded);
    s.starts_with("agy-openai-reasoning-v1:") || s.starts_with(ANTHROPIC_THOUGHT_SIGNATURE_PREFIX) || s.starts_with(RAW_THOUGHT_SIGNATURE_PREFIX)
}

/// Wraps an Anthropic thinking signature with a provider prefix as standard base64.
#[cfg(test)]
pub fn encode_thought_signature(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s == RAW_PLACEHOLDER_THOUGHT_SIGNATURE || s == PLACEHOLDER_THOUGHT_SIGNATURE {
        return PLACEHOLDER_THOUGHT_SIGNATURE.into();
    }
    B64.encode(format!("{ANTHROPIC_THOUGHT_SIGNATURE_PREFIX}{s}"))
}

/// Unwraps a signature made by [`encode_thought_signature`]; anything foreign returns "".
pub fn decode_anthropic_thought_signature(sig: &str) -> String {
    if is_placeholder_thought_signature(sig) {
        return String::new();
    }
    let Ok(decoded) = B64.decode(sig.trim()) else { return String::new() };
    let Ok(dec) = String::from_utf8(decoded) else { return String::new() };
    if let Some(rest) = dec.strip_prefix(ANTHROPIC_THOUGHT_SIGNATURE_PREFIX) {
        return rest.to_string();
    }
    if let Some(rest) = dec.strip_prefix(RAW_THOUGHT_SIGNATURE_PREFIX) {
        return rest.to_string();
    }
    String::new()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiRequest {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    pub contents: Vec<GeminiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_instruction: Option<GeminiContent>,
    #[serde(rename = "system_instruction", skip_serializing_if = "Option::is_none")]
    pub system_inst_snake: Option<GeminiContent>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<GeminiTool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<GeminiToolConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation_config: Option<GeminiGenConfig>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub safety_settings: Vec<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cached_content: String,
}

impl GeminiRequest {
    pub fn effective_system(&self) -> Option<&GeminiContent> {
        self.system_instruction.as_ref().or(self.system_inst_snake.as_ref())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct GeminiContent {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    pub parts: Vec<GeminiPart>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiPart {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "is_false")]
    pub thought: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thought_signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_data: Option<GeminiInlineData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_data: Option<GeminiFileData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_call: Option<GeminiFunctionCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_response: Option<GeminiFunctionResponse>,
}

impl GeminiPart {
    pub fn text(t: impl Into<String>) -> Self {
        Self { text: t.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiInlineData {
    pub mime_type: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiFileData {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mime_type: String,
    #[serde(rename = "fileUri")]
    pub file_uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct GeminiFunctionCall {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub args: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct GeminiFunctionResponse {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub response: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiTool {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub function_declarations: Vec<GeminiFunctionDeclaration>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiFunctionDeclaration {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters_json_schema: Option<Map<String, Value>>,
}

impl GeminiFunctionDeclaration {
    /// Schema from `parametersJsonSchema` when present, else legacy `parameters`.
    pub fn effective_parameters(&self) -> Option<&Map<String, Value>> {
        match &self.parameters_json_schema {
            Some(m) if !m.is_empty() => Some(m),
            _ => self.parameters.as_ref(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiToolConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_calling_config: Option<GeminiFunctionCallingConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiFunctionCallingConfig {
    /// AUTO, ANY, NONE.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_function_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiGenConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<i64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub max_output_tokens: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub response_mime_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_config: Option<GeminiThinkingConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiThinkingConfig {
    #[serde(skip_serializing_if = "is_false")]
    pub include_thoughts: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub thinking_budget: i64,
    /// MINIMAL, LOW, MEDIUM, HIGH.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thinking_level: String,
}

/// GenerateContentResponse (unary and SSE chunks).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiResponse {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<GeminiCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_metadata: Option<GeminiUsageMetadata>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model_version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub response_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiCandidate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<GeminiContent>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub finish_reason: String,
    pub index: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiUsageMetadata {
    #[serde(skip_serializing_if = "is_zero")]
    pub prompt_token_count: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub candidates_token_count: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub total_token_count: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub cached_content_token_count: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub thoughts_token_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GeminiModelList {
    pub models: Vec<GeminiModelInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct GeminiModelInfo {
    pub name: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub input_token_limit: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub output_token_limit: i64,
    pub supported_generation_methods: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_roundtrip() {
        let enc = encode_thought_signature("EqQBCkYIBxgCKkBabc");
        assert!(is_liftgate_synthetic_thought_signature(&enc));
        assert_eq!(decode_anthropic_thought_signature(&enc), "EqQBCkYIBxgCKkBabc");
        assert_eq!(encode_thought_signature("skip_thought_signature_validator"), PLACEHOLDER_THOUGHT_SIGNATURE);
        assert_eq!(B64.decode(PLACEHOLDER_THOUGHT_SIGNATURE).unwrap(), b"skip_thought_signature_validator");
        assert_eq!(decode_anthropic_thought_signature(PLACEHOLDER_THOUGHT_SIGNATURE), "");
        assert_eq!(decode_anthropic_thought_signature("bm90LW91cnM="), "");
        assert!(!is_liftgate_synthetic_thought_signature("bm90LW91cnM="));
    }

    #[test]
    fn request_parses_both_system_spellings_and_nulls() {
        let r: GeminiRequest =
            crate::jsonutil::from_slice_lenient(br#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}],"system_instruction":{"parts":[{"text":"sys"}]},"generationConfig":null}"#).unwrap();
        assert_eq!(r.effective_system().unwrap().parts[0].text, "sys");
        assert!(r.generation_config.is_none());
    }
}
