//! Minimal stdio MCP server exposing read-only gateway status tools, plus the
//! Antigravity hook entry points.

use anyhow::Result;
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub async fn run_mcp_server(gateway_base_url: &str) -> Result<()> {
    let base = gateway_base_url.trim_end_matches('/').to_string();
    let client = reqwest::Client::builder().timeout(Duration::from_secs(4)).build()?;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(line) else { continue };
        if let Some(resp) = handle_request(&client, &base, &req).await {
            let mut b = serde_json::to_vec(&resp)?;
            b.push(b'\n');
            out.write_all(&b).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

/// Returns None for notifications (no id), which get no response.
pub(crate) async fn handle_request(client: &reqwest::Client, base: &str, req: &Value) -> Option<Value> {
    let id = req.get("id").filter(|v| !v.is_null())?.clone();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let tool = |name: &str, desc: &str| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": {}}});
    let result = match method {
        "initialize" => json!({"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "liftgate-telemetry", "version": env!("CARGO_PKG_VERSION")}}),
        "tools/list" => json!({"tools": [
            tool("liftgate_status", "Get live status, active providers, model routing, and circuit breaker health of liftgate."),
            tool("liftgate_stats", "Get token usage, cache hit rate, average latency, and per-model breakdown from liftgate."),
            tool("liftgate_routes", "Inspect tier mapping (flash/pro), background guard, multimodal auto-routing, and fallback order."),
        ]}),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
            let (text, is_err) = call_tool(client, base, name).await;
            json!({"content": [{"type": "text", "text": text}], "isError": is_err})
        }
        "ping" => json!({}),
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {method}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

async fn call_tool(client: &reqwest::Client, base: &str, name: &str) -> (String, bool) {
    let resp = match client.get(format!("{base}/api/v1/overview")).send().await {
        Ok(r) => r,
        Err(e) => return (format!("liftgate gateway not reachable at {base}: {e}. Start it with `liftgate serve`."), true),
    };
    let status = resp.status().as_u16();
    let body = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => return (format!("failed to read gateway response: {e}"), true),
    };
    if status >= 400 {
        return (format!("gateway returned HTTP {status}: {}", String::from_utf8_lossy(&body)), true);
    }
    let Ok(p) = serde_json::from_slice::<Value>(&body) else { return (String::from_utf8_lossy(&body).into(), false) };
    let pretty = |v: Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    let g = |k: &str| p.get(k).cloned().unwrap_or(Value::Null);
    match name {
        "liftgate_status" => (pretty(json!({"gateway": base, "health": g("health"), "inFlight": g("inFlight"), "uptime": g("uptimeSec"), "models": g("models")})), false),
        "liftgate_stats" => (pretty(g("summary")), false),
        "liftgate_routes" => (pretty(json!({"routing": g("routing"), "guardrails": g("guardrails")})), false),
        _ => (format!("unknown tool: {name}"), true),
    }
}

/// Compatibility no-op for hooks.json files from plugin <= 1.0.0: always
/// prints `{}`. The IDE language server (2.5.x) panics in scrubMessage when a
/// SessionStart hook returns injectSteps, so the plugin no longer registers
/// lifecycle hooks; this keeps a stale hooks.json from killing a session.
pub fn run_session_start_hook() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut sink = vec![];
        let _ = std::io::stdin().take(256 * 1024).read_to_end(&mut sink);
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_millis(100));
    println!("{{}}");
}

/// PreToolUse guard: asks before interactive commands that hang agents.
pub fn run_pre_tool_use_hook() {
    let mut raw = vec![];
    let _ = std::io::stdin().take(512 * 1024).read_to_end(&mut raw);
    println!("{}", pre_tool_use_decision(&raw));
}

pub(crate) fn pre_tool_use_decision(raw: &[u8]) -> String {
    let allow = r#"{"decision":"allow"}"#.to_string();
    let Ok(p) = serde_json::from_slice::<Value>(raw) else { return allow };
    if p.pointer("/toolCall/name").and_then(|v| v.as_str()) != Some("run_command") {
        return allow;
    }
    let cmd = p.pointer("/toolCall/args/CommandLine").and_then(|v| v.as_str()).unwrap_or("");
    match detect_interactive_hang_risk(cmd) {
        Some(reason) => json!({"decision": "ask", "reason": format!("[liftgate PreToolUse guard] {reason}")}).to_string(),
        None => allow,
    }
}

pub fn detect_interactive_hang_risk(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    let fields: Vec<&str> = trimmed.split_whitespace().collect();
    let first = *fields.first()?;
    if ["vim", "vi", "nvim", "nano", "less", "more", "man", "top", "htop"].contains(&first) {
        return Some(format!("Command {first:?} opens an interactive full-screen TUI that will hang stdin; use a non-interactive alternative."));
    }
    let sub = fields.get(1).copied().unwrap_or("");
    if first == "git" && sub == "commit" {
        let has_msg = [" -m ", " -m\"", " --message", " --no-edit", " -F ", " -am "].iter().any(|m| trimmed.contains(m));
        if !has_msg {
            return Some("`git commit` without `-m`/`--no-edit` opens an interactive editor and hangs; pass `-m \"...\"`.".into());
        }
    }
    if first == "git" && sub == "rebase" && (trimmed.contains(" -i") || trimmed.contains(" --interactive")) {
        return Some("Interactive `git rebase -i` requires a TTY editor and will hang.".into());
    }
    None
}
