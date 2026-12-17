//! Wire-format translation between Antigravity's Gemini protocol and upstream APIs.

pub mod anthropic;
pub mod gemini;
pub mod openai;
pub mod replay_cache;
pub mod responses;
pub mod sanitize;
pub mod sse;
pub mod translate_req;
pub mod translate_resp;

pub use anthropic::*;
pub use gemini::*;
pub use openai::{OpenAIResponse, OpenAIStreamTranslator, gemini_to_openai, openai_unary_to_gemini, validate_openai_unary};
pub use replay_cache::{DEFAULT_REPLAY_CACHE, ReplayCache};
pub use responses::{ResponsesObject, ResponsesOptions, ResponsesStreamTranslator, collect_responses_sse, gemini_to_responses, responses_unary_to_gemini};
pub use sse::{SseParser, StreamTranslator};
pub use translate_req::{TranslateOptions, gemini_to_anthropic};
pub use translate_resp::{AnthropicStreamTranslator, anthropic_unary_to_gemini};

#[cfg(test)]
mod tests;
