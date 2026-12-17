//! Incremental Server-Sent Events parsing shared by all stream translators.

use super::gemini::GeminiResponse;
use anyhow::Result;

/// One SSE event: optional `event:` name and the joined `data:` lines.
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

/// Push parser: feed raw bytes in arbitrary chunks, get complete events.
/// Lines are split on `\n` (a trailing `\r` is dropped), `:` lines are
/// comments, and a blank line terminates an event.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event: String,
    data: Vec<String>,
    max_line: usize,
}

impl SseParser {
    pub fn new() -> Self {
        Self { max_line: 8 << 20, ..Default::default() }
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>> {
        self.buf.extend_from_slice(chunk);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line).into_owned();
            if let Some(ev) = self.handle_line(&line) {
                out.push(ev);
            }
        }
        if self.buf.len() > self.max_line {
            anyhow::bail!("SSE line exceeds {} bytes", self.max_line);
        }
        Ok(out)
    }

    /// Flushes a trailing partial line and any pending event at end of stream.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut out = vec![];
        if !self.buf.is_empty() {
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.buf)).trim_end_matches('\r').to_string();
            if let Some(ev) = self.handle_line(&line) {
                out.push(ev);
            }
        }
        if let Some(ev) = self.take_event() {
            out.push(ev);
        }
        out
    }

    fn take_event(&mut self) -> Option<SseEvent> {
        if self.data.is_empty() {
            self.event.clear();
            return None;
        }
        let data = self.data.join("\n").trim().to_string();
        self.data.clear();
        Some(SseEvent { event: std::mem::take(&mut self.event), data })
    }

    fn handle_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.take_event();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            self.event = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("data:") {
            self.data.push(rest.trim().to_string());
        }
        None
    }
}

/// A stateful upstream-SSE → Gemini-chunk translator.
pub trait StreamTranslator: Send {
    /// Handles one upstream event, returning Gemini chunks to emit.
    fn on_event(&mut self, ev: &SseEvent) -> Result<Vec<GeminiResponse>>;
    /// Called at end of stream; returns trailing chunks (tool calls, stop).
    fn finish(&mut self) -> Result<Vec<GeminiResponse>>;
    /// Usage gathered so far.
    fn usage(&self) -> super::UsageSnapshot;
}

/// Runs a translator over a complete byte buffer.
#[cfg(test)]
pub fn translate_all(t: &mut dyn StreamTranslator, body: &[u8]) -> Result<Vec<GeminiResponse>> {
    let mut p = SseParser::new();
    let mut out = vec![];
    for ev in p.feed(body)? {
        out.extend(t.on_event(&ev)?);
    }
    for ev in p.finish() {
        out.extend(t.on_event(&ev)?);
    }
    out.extend(t.finish()?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_chunks_crlf_and_comments() {
        let mut p = SseParser::new();
        let mut evs = p.feed(b": keepalive\r\nevent: message_start\r\ndata: {\"a\":").unwrap();
        assert!(evs.is_empty());
        evs.extend(p.feed(b"1}\r\n\r\ndata: x\n").unwrap());
        evs.extend(p.finish());
        assert_eq!(evs, vec![SseEvent { event: "message_start".into(), data: "{\"a\":1}".into() }, SseEvent { event: String::new(), data: "x".into() },]);
    }
}
