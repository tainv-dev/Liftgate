//! Behavior tests ported from the Go protocol package.

use super::openai::*;
use super::replay_cache::ReplayCache;
use super::responses::*;
use super::sanitize::sanitize_tool_pairs;
use super::sse::translate_all;
use super::translate_req::*;
use super::translate_resp::*;
use super::*;
use crate::config::{ModelConfig, ThinkingConfig};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => panic!("not an object"),
    }
}

fn req(v: Value) -> GeminiRequest {
    crate::jsonutil::from_value_lenient(v).unwrap()
}

fn sse(lines: &[&str]) -> Vec<u8> {
    let mut s = lines.join("\n");
    s.push('\n');
    s.into_bytes()
}

fn adaptive_model() -> ModelConfig {
    ModelConfig {
        id: "MiniMax-M3.1-Flash".into(),
        supports_tools: true,
        reasoning: true,
        max_tokens: 512_000,
        default_max_out: 32_768,
        thinking: ThinkingConfig {
            mode: "anthropic-adaptive".into(),
            efforts: ["minimal", "low", "medium", "high", "xhigh", "max"].iter().map(|s| s.to_string()).collect(),
            default_level: "high".into(),
            budget_tokens: 0,
        },
        ..Default::default()
    }
}

fn all_parts(chunks: &[GeminiResponse]) -> Vec<GeminiPart> {
    chunks.iter().flat_map(|c| c.candidates.iter()).filter_map(|c| c.content.as_ref()).flat_map(|c| c.parts.clone()).collect()
}

#[test]
fn gemini_to_anthropic_translation() {
    let r = req(json!({
        "systemInstruction": {"parts": [{"text": "You are a helpful engineer."}]},
        "tools": [{"functionDeclarations": [{"name": "read_file", "description": "Read a file",
            "parameters": {"type": "OBJECT", "properties": {"path": {"type": "STRING"}}, "required": ["path"]}}]}],
        "contents": [
            {"role": "user", "parts": [{"text": "Read main.go"}]},
            {"role": "model", "parts": [
                {"text": "Let me check", "thought": true, "thoughtSignature": encode_thought_signature("sig_abc")},
                {"functionCall": {"name": "read_file", "args": {"path": "main.go"}}}]},
            {"role": "user", "parts": [{"functionResponse": {"name": "read_file", "response": {"output": "package main"}}}]}
        ],
        "generationConfig": {"thinkingConfig": {"thinkingLevel": "LOW"}}
    }));
    let opts = TranslateOptions { model: adaptive_model(), stream: true, prompt_cache: true, ..Default::default() };
    let out = gemini_to_anthropic(&r, &opts).unwrap();
    assert_eq!(out.model, "MiniMax-M3.1-Flash");
    assert!(out.system[0].cache_control.is_some());
    assert_eq!(out.tools[0].input_schema["type"], "object");
    assert_eq!(out.tools[0].input_schema["properties"]["path"]["type"], "string");
    assert_eq!(out.thinking.as_ref().unwrap().kind, "adaptive");
    assert_eq!(out.output_config.as_ref().unwrap().effort, "low");
    // thinking block restored with the decoded signature, before tool_use
    assert_eq!(out.messages[1].content[0].kind, "thinking");
    assert_eq!(out.messages[1].content[0].signature, "sig_abc");
    let use_id = &out.messages[1].content[1].id;
    assert!(!use_id.is_empty());
    assert_eq!(use_id, &out.messages[2].content[0].tool_use_id);
    assert!(out.messages[0].content[0].cache_control.is_some());
    assert!(out.messages[2].content[0].cache_control.is_some());

    let bg = gemini_to_anthropic(&r, &TranslateOptions { model: adaptive_model(), prompt_cache: true, skip_cache: true, effort_override: "minimal".into(), ..Default::default() }).unwrap();
    assert!(bg.system[0].cache_control.is_none());
    assert!(bg.messages[2].content[0].cache_control.is_none());
}

#[test]
fn enabled_thinking_budget_and_temperature() {
    let mut m = adaptive_model();
    m.thinking.mode = "enabled".into();
    let r = req(json!({"contents": [{"role": "user", "parts": [{"text": "x"}]}],
        "generationConfig": {"temperature": 1.7, "maxOutputTokens": 4000, "thinkingConfig": {"thinkingLevel": "HIGH"}}}));
    let out = gemini_to_anthropic(&r, &TranslateOptions { model: m, ..Default::default() }).unwrap();
    let t = out.thinking.unwrap();
    assert_eq!(t.kind, "enabled");
    assert!(t.budget_tokens < out.max_tokens);
    assert!(out.temperature.is_none());
}

#[test]
fn clamp_effort_picks_nearest() {
    let sup: Vec<String> = ["low", "high"].iter().map(|s| s.to_string()).collect();
    assert_eq!(clamp_effort("medium", &sup), "low");
    assert_eq!(clamp_effort("max", &sup), "high");
    assert_eq!(clamp_effort("HIGH", &sup), "high");
    assert_eq!(clamp_effort("weird", &sup), "high");
    assert_eq!(clamp_effort("ultra", &[]), "ultra");
}

#[test]
fn stream_anthropic_to_gemini() {
    let body = sse(&[
        "event: message_start",
        r#"data: {"type":"message_start","message":{"id":"msg_123","stop_reason":null,"usage":{"input_tokens":100,"cache_read_input_tokens":80}}}"#,
        "",
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Step 1"}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"SIG"}}"#,
        "",
        r#"data: {"type":"content_block_stop","index":0}"#,
        "",
        r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"text"}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hello world"}}"#,
        "",
        r#"data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"ls"}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"/tmp\"}"}}"#,
        "",
        r#"data: {"type":"content_block_stop","index":2}"#,
        "",
        r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}"#,
        "",
        r#"data: {"type":"message_stop"}"#,
        "",
    ]);
    let cache = Arc::new(ReplayCache::new(16, 1 << 20, Duration::from_secs(60)));
    let mut t = AnthropicStreamTranslator::new("minimax/MiniMax-M3.1-Flash", Some(cache.clone()));
    let chunks = translate_all(&mut t, &body).unwrap();
    let parts = all_parts(&chunks);
    assert!(parts[0].thought && parts[0].text == "Step 1");
    assert_eq!(parts[1].text, "Hello world");
    let fc = parts[2].function_call.as_ref().unwrap();
    assert_eq!(fc.name, "ls");
    assert_eq!(fc.args["path"], "/tmp");
    assert_eq!(parts[2].thought_signature, PLACEHOLDER_THOUGHT_SIGNATURE);
    let last = chunks.last().unwrap();
    assert_eq!(last.candidates[0].finish_reason, "STOP");
    let u = last.usage_metadata.as_ref().unwrap();
    assert_eq!(u.prompt_token_count, 180);
    assert_eq!(u.candidates_token_count, 42);
    assert_eq!(u.cached_content_token_count, 80);
    assert_eq!(t.usage().response_id, "msg_123");
    assert_eq!(cache.lookup_thinking("Step 1"), "SIG");
    // every chunk serializes with the Gemini field names
    let v = serde_json::to_value(&chunks[0]).unwrap();
    assert_eq!(v["candidates"][0]["content"]["role"], "model");
    assert_eq!(v["responseId"], "msg_123");
}

#[test]
fn stream_anthropic_null_and_truncated_tool_args() {
    let body = sse(&[
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"run","input":{}}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"null"}}"#,
        "",
        r#"data: {"type":"content_block_stop","index":0}"#,
        "",
        r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t2","name":"cut"}}"#,
        "",
        r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"a\":"}}"#,
        "",
    ]);
    let mut t = AnthropicStreamTranslator::new("m", None);
    let chunks = translate_all(&mut t, &body).unwrap();
    let parts = all_parts(&chunks);
    for p in &parts[..2] {
        let v = serde_json::to_value(p).unwrap();
        assert!(v["functionCall"]["args"].is_object(), "args must be an object: {v}");
    }
    assert_eq!(chunks.last().unwrap().candidates[0].finish_reason, "STOP");
}

#[test]
fn stream_anthropic_error_event() {
    let body = sse(&[r#"data: {"type":"error","error":{"type":"overloaded_error","message":"busy"}}"#, ""]);
    let err = translate_all(&mut AnthropicStreamTranslator::new("m", None), &body).unwrap_err();
    assert!(err.to_string().contains("overloaded_error"));
}

#[test]
fn decode_tool_args_cases() {
    assert!(decode_tool_args("").is_empty());
    assert!(decode_tool_args("null").is_empty());
    assert!(decode_tool_args("[1]").is_empty());
    assert!(decode_tool_args("{bad").is_empty());
    assert_eq!(decode_tool_args(r#"{"a":1}"#)["a"], 1);
}

#[test]
fn unary_anthropic() {
    let resp: AnthropicResponse = serde_json::from_value(json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "m", "stop_reason": "max_tokens",
        "content": [{"type": "thinking", "thinking": "hmm", "signature": "S"}, {"type": "text", "text": "hi"},
                    {"type": "tool_use", "id": "t", "name": "f", "input": {"x": 1}}],
        "usage": {"input_tokens": 5, "output_tokens": 7, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}
    }))
    .unwrap();
    let cache = ReplayCache::new(4, 1 << 20, Duration::from_secs(60));
    let (g, u) = anthropic_unary_to_gemini(&resp, "p/m", Some(&cache));
    assert_eq!(g.candidates[0].finish_reason, "MAX_TOKENS");
    assert_eq!(g.candidates[0].content.as_ref().unwrap().parts.len(), 3);
    assert_eq!(u.output_tokens, 7);
    assert_eq!(cache.lookup_thinking("hmm"), "S");
}

#[test]
fn sanitize_orphans_and_valid_pairs() {
    let msgs: Vec<AnthropicMessage> = serde_json::from_value(json!([
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "ghost", "content": "lost"}, {"type": "text", "text": "hi"}]},
        {"role": "assistant", "content": [{"type": "tool_use", "id": "a", "name": "f", "input": {"q": 1}},
                                          {"type": "tool_use", "id": "b", "name": "g", "input": {}}]},
        {"role": "user", "content": [{"type": "text", "text": "x"}, {"type": "tool_result", "tool_use_id": "a", "content": "ok"}]}
    ]))
    .unwrap();
    let out = sanitize_tool_pairs(msgs);
    assert_eq!(out[0].content[0].kind, "text");
    assert!(out[0].content[0].text.starts_with("[Earlier tool result]"));
    assert_eq!(out[1].content[0].kind, "tool_use");
    assert_eq!(out[1].content[1].kind, "text");
    assert!(out[1].content[1].text.contains("Earlier tool call g"));
    assert_eq!(out[2].content[0].kind, "tool_result"); // moved to front
}

#[test]
fn sanitize_neutralizes_degraded_loop_and_markup() {
    let msgs: Vec<AnthropicMessage> = serde_json::from_value(json!([
        {"role": "user", "content": [{"type": "text", "text": "go"}]},
        {"role": "assistant", "content": [{"type": "text", "text": "<function=run><parameter=cmd>ls</parameter></function>"},
                                          {"type": "tool_use", "id": "e", "name": "run", "input": {}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "e", "content": "invalid arguments: got null"}]}
    ]))
    .unwrap();
    let out = sanitize_tool_pairs(msgs);
    let s = serde_json::to_string(&out).unwrap();
    assert!(!s.contains("<function="));
    assert!(!s.contains("\"tool_use\""));
    assert!(!s.contains("\"tool_result\""));
}

#[test]
fn parameters_json_schema_and_model_role_function_response() {
    let r = req(json!({
        "tools": [{"functionDeclarations": [{"name": "f", "parametersJsonSchema": {"$schema": "x", "type": "object",
            "properties": {"items": {"type": "array", "minItems": "1"}}}}]}],
        "contents": [
            {"role": "user", "parts": [{"text": "q"}]},
            {"role": "model", "parts": [{"functionCall": {"id": "c1", "name": "f", "args": {}}}]},
            {"role": "model", "parts": [{"functionResponse": {"id": "c1", "name": "f", "response": {"result": "done"}}}]}
        ]
    }));
    let mut m = adaptive_model();
    m.reasoning = false;
    let out = gemini_to_anthropic(&r, &TranslateOptions { model: m, ..Default::default() }).unwrap();
    let schema = &out.tools[0].input_schema;
    assert!(!schema.contains_key("$schema"));
    assert_eq!(schema["properties"]["items"]["minItems"], 1);
    let last = out.messages.last().unwrap();
    assert_eq!(last.role, "user");
    assert_eq!(last.content[0].kind, "tool_result");
    assert_eq!(last.content[0].content, Some(Value::String("done".into())));
}

#[test]
fn signatures_emitted_are_valid_base64() {
    let resp: AnthropicResponse = serde_json::from_value(json!({"content": [{"type": "tool_use", "id": "t", "name": "f"}]})).unwrap();
    let (g, _) = anthropic_unary_to_gemini(&resp, "m", None);
    for p in &g.candidates[0].content.as_ref().unwrap().parts {
        if !p.thought_signature.is_empty() {
            assert!(B64.decode(&p.thought_signature).is_ok());
            assert!(!is_liftgate_synthetic_thought_signature(&p.thought_signature));
        }
    }
}

// ---------- OpenAI Chat Completions ----------

fn oai_model() -> ModelConfig {
    ModelConfig { id: "gpt-5-mini".into(), supports_tools: true, reasoning: true, max_tokens: 32768, ..Default::default() }
}

#[test]
fn gemini_to_openai_request_and_stream() {
    let r = req(json!({
        "systemInstruction": {"parts": [{"text": "sys"}]},
        "tools": [{"functionDeclarations": [{"name": "ls", "parameters": {"type": "OBJECT", "properties": {}}}]}],
        "toolConfig": {"functionCallingConfig": {"mode": "ANY", "allowedFunctionNames": ["ls"]}},
        "contents": [{"role": "user", "parts": [{"text": "list"}, {"inlineData": {"mimeType": "image/png", "data": "AAA"}}]}],
        "generationConfig": {"thinkingConfig": {"thinkingLevel": "HIGH"}}
    }));
    let o = gemini_to_openai(&r, &TranslateOptions { model: oai_model(), stream: true, ..Default::default() }).unwrap();
    assert_eq!(o.messages.len(), 2);
    assert_eq!(o.messages[0].role, "system");
    assert!(o.messages[1].content.as_ref().unwrap().is_array());
    assert_eq!(o.reasoning_effort, "high");
    assert_eq!(o.tool_choice.as_ref().unwrap()["function"]["name"], "ls");
    assert!(o.stream_options.as_ref().unwrap().include_usage);

    let body = sse(&[
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"reasoning_content":"think"},"finish_reason":null}]}"#,
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"Hi"}}]}"#,
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":3,"id":"call_b","function":{"name":"second","arguments":"{}"}}]}}]}"#,
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_a","function":{"name":"first","arguments":"{\"p\":"}}]}}]}"#,
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"function":{"arguments":"1}"}}]},"finish_reason":"tool_calls"}]}"#,
        r#"data: {"id":"c1","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":9,"prompt_tokens_details":{"cached_tokens":60}}}"#,
        "data: [DONE]",
        "",
    ]);
    let mut t = OpenAIStreamTranslator::new("oai/gpt-5-mini");
    let chunks = translate_all(&mut t, &body).unwrap();
    let parts = all_parts(&chunks);
    assert!(parts[0].thought);
    assert_eq!(parts[1].text, "Hi");
    assert_eq!(parts[2].function_call.as_ref().unwrap().name, "first");
    assert_eq!(parts[2].function_call.as_ref().unwrap().args["p"], 1);
    assert_eq!(parts[3].function_call.as_ref().unwrap().name, "second");
    let u = t.usage();
    assert_eq!((u.input_tokens, u.cache_read_tokens, u.output_tokens), (40, 60, 9));
}

#[test]
fn openai_sanitize_pairs() {
    let r = req(json!({"contents": [
        {"role": "user", "parts": [{"functionResponse": {"id": "ghost", "name": "x", "response": {"output": "o"}}}]},
        {"role": "model", "parts": [{"functionCall": {"id": "a", "name": "f", "args": {}}}, {"functionCall": {"id": "b", "name": "g", "args": {}}}]},
        {"role": "user", "parts": [{"functionResponse": {"id": "a", "name": "f", "response": {"output": "ok"}}}]}
    ]}));
    let o = gemini_to_openai(&r, &TranslateOptions { model: oai_model(), ..Default::default() }).unwrap();
    assert_eq!(o.messages[0].role, "user");
    assert!(o.messages[0].content.as_ref().unwrap().as_str().unwrap().starts_with("[Earlier tool result]"));
    assert_eq!(o.messages[1].tool_calls.len(), 1);
    assert!(o.messages[1].content.as_ref().unwrap().as_str().unwrap().contains("Earlier tool call g"));
    assert_eq!(o.messages[2].role, "tool");
}

#[test]
fn openai_stream_errors() {
    let err = translate_all(&mut OpenAIStreamTranslator::new("m"), &sse(&[r#"data: {"error":{"message":"rate limited","type":"rate_limit"}}"#, ""])).unwrap_err();
    assert!(err.to_string().contains("rate_limit: rate limited"));
    let err = translate_all(&mut OpenAIStreamTranslator::new("m"), &sse(&["data: {not json", ""])).unwrap_err();
    assert!(err.to_string().contains("no valid JSON chunks"));
    let err = translate_all(&mut OpenAIStreamTranslator::new("m"), b": keepalive\n\n").unwrap_err();
    assert!(err.to_string().contains("without any valid chunks"));
    let ok = translate_all(&mut OpenAIStreamTranslator::new("m"), &sse(&["data: {bad", r#"data: {"choices":[{"delta":{"content":"x"}}]}"#, ""])).unwrap();
    assert_eq!(all_parts(&ok)[0].text, "x");
    let unary: OpenAIResponse = serde_json::from_str(r#"{"error":{"message":"bad key","code":401}}"#).unwrap();
    assert!(validate_openai_unary(&unary).is_err());
}

// ---------- OpenAI Responses / Codex ----------

fn codex_opts() -> ResponsesOptions {
    ResponsesOptions {
        base: TranslateOptions {
            model: ModelConfig {
                id: "gpt-5.3-codex".into(),
                supports_tools: true,
                reasoning: true,
                thinking: ThinkingConfig { default_level: "medium".into(), ..Default::default() },
                ..Default::default()
            },
            prompt_cache: true,
            prompt_cache_key: "liftgate-codex-1".into(),
            ..Default::default()
        },
        subscription: true,
        codex_backend: true,
        ..Default::default()
    }
}

#[test]
fn responses_codex_backend() {
    let r = req(json!({
        "systemInstruction": {"parts": [{"text": "Be terse."}]},
        "generationConfig": {"temperature": 0.7, "maxOutputTokens": 999},
        "tools": [{"functionDeclarations": [{"name": "grep_search", "parameters": {"type": "object", "properties": {
            "query": {"type": "string", "pattern": "^[\\p{L}\\P{C}]+$"},
            "plain": {"type": "string", "pattern": "^[a-z]+$"},
            "nested": {"type": "array", "items": {"type": "string", "pattern": "\\p{Greek}+"}}}}}]}],
        "contents": [{"role": "user", "parts": [{"text": "hello"}]}, {"role": "model", "parts": [{"text": "hi there"}]}]
    }));
    let out = gemini_to_responses(&r, &codex_opts()).unwrap();
    assert!(out.stream);
    assert_eq!(out.store, Some(false));
    assert_eq!(out.instructions, "Be terse.");
    assert!(out.max_output_tokens == 0 && out.temperature.is_none() && out.top_p.is_none());
    assert!(out.parallel_tool_calls.is_none());
    let reasoning = out.reasoning.as_ref().unwrap();
    assert_eq!((reasoning.effort.as_str(), reasoning.summary.as_str()), ("medium", "auto"));
    assert_eq!(out.include, vec!["reasoning.encrypted_content"]);
    assert_eq!(out.prompt_cache_key, "liftgate-codex-1");
    assert_eq!(out.input.len(), 2);
    assert_eq!(out.input[0], json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello"}]}));
    assert_eq!(out.input[1]["content"][0]["type"], "output_text");
    let props = &out.tools[0].parameters.as_ref().unwrap()["properties"];
    assert!(props["query"].get("pattern").is_none());
    assert_eq!(props["plain"]["pattern"], "^[a-z]+$");
    assert!(props["nested"]["items"].get("pattern").is_none());

    let d = gemini_to_responses(&GeminiRequest::default(), &codex_opts()).unwrap();
    assert_eq!(d.instructions, "You are a helpful coding assistant.");
    assert_eq!(d.input[0]["content"][0]["text"], "Hello");
}

fn encode_responses_replay_sig(call: Value, prefix: Vec<Value>) -> String {
    let body = serde_json::to_string(&json!({"call": call, "prefix": prefix})).unwrap();
    B64.encode(format!("agy-openai-reasoning-v1:{body}"))
}

#[test]
fn responses_codex_replay_sanitization() {
    let sig = encode_responses_replay_sig(
        json!({"type": "function_call", "id": "fc_abc123", "call_id": "call_1", "name": "ping", "arguments": "{}"}),
        vec![json!({"type": "reasoning", "id": "rs_abc123", "encrypted_content": "enc-1"}), json!({"type": "item_reference", "id": "msg_9"})],
    );
    let r = req(json!({"contents": [
        {"role": "user", "parts": [{"text": "ping"}]},
        {"role": "model", "parts": [{"text": "calling", "thoughtSignature": sig, "functionCall": {"id": "call_1", "name": "ping", "args": {}}}]},
        {"role": "user", "parts": [{"functionResponse": {"id": "call_1", "name": "ping", "response": {"ok": true}}}]}
    ]}));
    let out = gemini_to_responses(&r, &codex_opts()).unwrap();
    for it in &out.input {
        assert_ne!(it["type"], "item_reference");
        if let Some(id) = it.get("id").and_then(Value::as_str) {
            assert!(!["rs_", "fc_", "resp_", "msg_"].iter().any(|p| id.starts_with(p)), "server id kept: {it}");
        }
        if it["type"] == "function_call" {
            assert_eq!(it["call_id"], "call_1");
        }
    }
}

#[test]
fn responses_dedupes_replayed_message_and_orphans() {
    let sig = encode_responses_replay_sig(
        json!({"type": "function_call", "call_id": "call_ok", "name": "read_file", "arguments": "{\"path\":\"a.go\"}"}),
        vec![
            json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "enc_1"}),
            json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Checking file..."}]}),
        ],
    );
    let r = req(json!({"contents": [
        {"role": "user", "parts": [{"text": "Inspect a.go"}]},
        {"role": "model", "parts": [{"text": "Checking file..."},
            {"thoughtSignature": sig, "functionCall": {"id": "call_ok", "name": "read_file", "args": {"path": "a.go"}}},
            {"functionCall": {"id": "call_orphan", "name": "run_cmd", "args": {}}}]},
        {"role": "user", "parts": [{"functionResponse": {"id": "call_ok", "name": "read_file", "response": {"output": "package a"}}},
            {"functionResponse": {"id": "call_ghost", "name": "ghost", "response": {"output": "nope"}}}]}
    ]}));
    let opts = ResponsesOptions {
        base: TranslateOptions { model: ModelConfig { id: "gpt-5.4".into(), supports_tools: true, ..Default::default() }, ..Default::default() },
        official_openai: true,
        ..Default::default()
    };
    let out = gemini_to_responses(&r, &opts).unwrap();
    let s = serde_json::to_string(&out.input).unwrap();
    assert_eq!(s.matches("Checking file...").count(), 1, "{s}");
    assert!(!s.contains("call_orphan") && !s.contains("call_ghost"));
    assert!(s.contains("call_ok"));

    let inc: ResponsesObject = serde_json::from_value(json!({"id": "resp_inc", "status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"},
        "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Partial answer"}]}]}))
    .unwrap();
    let (g, _) = responses_unary_to_gemini(&inc, "openai/gpt-5.4", true, &ReplayCache::new(4, 1 << 20, Duration::from_secs(60))).unwrap();
    assert_eq!(g.candidates[0].finish_reason, "MAX_TOKENS");
    assert_eq!(g.candidates[0].content.as_ref().unwrap().parts[0].text, "Partial answer");
}

#[test]
fn responses_stream_with_reasoning_replay() {
    let cache = Arc::new(ReplayCache::new(16, 1 << 20, Duration::from_secs(60)));
    let body = sse(&[
        r#"data: {"type":"response.created","response":{"id":"resp_1","status":"in_progress","output":[]}}"#,
        r#"data: {"type":"response.reasoning_summary_text.delta","delta":"plan"}"#,
        r#"data: {"type":"response.output_text.delta","delta":"Let me read."}"#,
        r#"data: {"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[
            {"type":"reasoning","id":"rs_1","encrypted_content":"ENC","summary":[{"type":"summary_text","text":"plan"}]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Let me read."}]},
            {"type":"function_call","call_id":"call_1","name":"read_file","arguments":"{\"path\":\"a.go\"}"}],
            "usage":{"input_tokens":50,"output_tokens":20,"input_tokens_details":{"cached_tokens":30},"output_tokens_details":{"reasoning_tokens":5}}}}"#,
        "",
    ]);
    // the completed event spans multiple physical lines above; join it
    let joined: String = String::from_utf8(body).unwrap().replace("\n            ", "");
    let mut t = ResponsesStreamTranslator::new("openai/gpt-5.4", true, Some(cache.clone()));
    let chunks = translate_all(&mut t, joined.as_bytes()).unwrap();
    let parts = all_parts(&chunks);
    assert!(parts[0].thought);
    assert_eq!(parts[1].text, "Let me read.");
    assert_eq!(parts[2].function_call.as_ref().unwrap().name, "read_file");
    assert_eq!(parts.len(), 3, "text must not be duplicated: {parts:?}");
    let u = t.usage();
    assert_eq!((u.input_tokens, u.cache_read_tokens, u.thought_tokens), (20, 30, 5));
    let args = obj(json!({"path": "a.go"}));
    let replay = cache.lookup_responses("call_1", "read_file", &args).unwrap();
    assert_eq!(replay.prefix.len(), 2);

    // Replaying the call on the next turn re-emits the encrypted reasoning.
    let r = req(json!({"contents": [
        {"role": "user", "parts": [{"text": "go"}]},
        {"role": "model", "parts": [{"text": "Let me read."}, {"thoughtSignature": PLACEHOLDER_THOUGHT_SIGNATURE, "functionCall": {"id": "call_1", "name": "read_file", "args": {"path": "a.go"}}}]},
        {"role": "user", "parts": [{"functionResponse": {"id": "call_1", "name": "read_file", "response": {"output": "x"}}}]}
    ]}));
    let opts = ResponsesOptions {
        base: TranslateOptions { model: ModelConfig { id: "gpt-5.4".into(), supports_tools: true, ..Default::default() }, replay_cache: Some(cache), ..Default::default() },
        official_openai: true,
        ..Default::default()
    };
    let out = gemini_to_responses(&r, &opts).unwrap();
    let s = serde_json::to_string(&out.input).unwrap();
    assert!(s.contains("\"encrypted_content\":\"ENC\""));
    assert_eq!(s.matches("Let me read.").count(), 1);
}

#[test]
fn responses_replay_cache_eligibility() {
    for (official, prefix, want) in [
        (false, vec![json!({"type": "reasoning", "encrypted_content": "secret"})], false),
        (true, vec![], false),
        (true, vec![json!({"type": "reasoning", "encrypted_content": ""})], false),
        (true, vec![json!({"type": "reasoning", "encrypted_content": "secret"})], true),
    ] {
        let cache = ReplayCache::new(16, 1 << 20, Duration::from_secs(3600));
        let mut output = prefix.clone();
        output.push(json!({"type": "function_call", "call_id": "call_cache_test", "name": "tool", "arguments": "{}"}));
        let resp = ResponsesObject { status: "completed".into(), output, ..Default::default() };
        responses_unary_to_gemini(&resp, "m", official, &cache).unwrap();
        assert_eq!(cache.lookup_responses("call_cache_test", "tool", &Map::new()).is_some(), want, "official={official} prefix={prefix:?}");
    }
}

#[test]
fn collect_responses_sse_variants() {
    let done = sse(&[r#"data: {"type":"response.completed","response":{"id":"r1","status":"completed","output":[]}}"#, ""]);
    assert_eq!(collect_responses_sse(&done).unwrap().id, "r1");
    let deltas = sse(&[
        r#"data: {"type":"response.created","response":{"id":"r2","model":"gpt"}}"#,
        r#"data: {"type":"response.output_text.delta","delta":"po"}"#,
        r#"data: {"type":"response.output_text.delta","delta":"ng"}"#,
        "",
    ]);
    let o = collect_responses_sse(&deltas).unwrap();
    assert_eq!(o.id, "r2");
    assert_eq!(o.output[0]["content"][0]["text"], "pong");
    let failed = sse(&[r#"data: {"type":"response.failed","response":{"error":{"code":"x","message":"quota exceeded"}}}"#, ""]);
    assert!(collect_responses_sse(&failed).unwrap_err().to_string().contains("quota exceeded"));
    assert!(collect_responses_sse(b"").is_err());
}

#[test]
fn responses_effort_mapping_passes_new_levels() {
    let astra: Vec<String> = ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"].iter().map(|s| s.to_string()).collect();
    assert_eq!(map_responses_effort("max", &astra), "max");
    assert_eq!(map_responses_effort("XHigh", &astra), "xhigh");
    // Client modes the backend lists but rejects as an effort.
    assert_eq!(map_responses_effort("ultra", &astra), "max");
    assert_eq!(map_responses_effort("persistent", &astra), "max");
    let older: Vec<String> = ["low", "medium", "high", "xhigh"].iter().map(|s| s.to_string()).collect();
    assert_eq!(map_responses_effort("ultra", &older), "xhigh");
    assert_eq!(map_responses_effort("max", &[]), "xhigh");
    assert_eq!(map_responses_effort("minimal", &[]), "minimal");
    assert_eq!(map_responses_effort("weird", &[]), "high");
}

#[test]
fn request_signals() {
    let r = req(json!({"systemInstruction": {"parts": [{"text": "s"}]}, "tools": [{"functionDeclarations": [{"name": "f"}]}],
        "contents": [{"role": "user", "parts": [{"text": "hello there"}, {"inlineData": {"mimeType": "IMAGE/png", "data": "x"}}]}]}));
    let s = extract_request_signals(&r);
    assert!(s.has_image && s.has_tools && !s.has_video);
    assert_eq!(s.last_user_preview, "hello there");
    assert_eq!(s.approx_input_tokens, 3);
}
