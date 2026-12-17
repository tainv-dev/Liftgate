---
name: moonagy
description: Configure, monitor, and diagnose the local moonagy gateway for custom MoonAGY/BYOK models, local LLMs, and ChatGPT subscriptions in Google Antigravity.
---

# moonagy Agent Playbook

Use this skill when the user asks to configure third-party or local models in Antigravity, inspect gateway health, check cache hit rate / latency / routing, or troubleshoot `moonagy`.

## 1. Read-Only Observability (MCP First)
When the `moonagy-telemetry` MCP server is enabled, prefer its read-only tools first:
- `moonagy_status` — gateway uptime, endpoint, provider & circuit-breaker health, Antigravity sync state
- `moonagy_stats` — request totals, cache hit rate, TTFT/latency, per-model breakdown, recent request metadata
- `moonagy_routes` — active tier mappings (`flash`, `flash_lite`, `pro`), background guard, multimodal auto-route, fallback order

## 2. Non-Interactive CLI for Agents (`--json`)
When shell access is available, all common setup and diagnostics tasks run cleanly in one command:
- **Full diagnostics**: `moonagy doctor --json`
- **Auto-detect & add local runtimes** (Ollama, LM Studio, vLLM, llama.cpp): `moonagy detect-local --add --sync --json`
- **Add any cloud provider** (using env var for secret safety):
  `moonagy add-provider --preset openrouter --api-key-env OPENROUTER_API_KEY --model anthropic/claude-sonnet-4.5 --sync --json`
  Supported presets: `anthropic`, `openai`, `openai-responses`, `openrouter`, `deepseek`, `groq`, `together`, `fireworks`, `gemini`, `qwen`, `zai`, `kimi`, `ollama`, `lmstudio`, `chatgpt`
- **Verify tool-calling compatibility**: `moonagy test-tools --provider <id> --model <modelId> --json`
- **ChatGPT Subscription OAuth**: `moonagy chatgpt status --json` / `moonagy chatgpt models --add --sync --json`
- **Sync Antigravity (App 2.0 / IDE / CLI)**: `moonagy sync-antigravity`

## 3. UI Control Planes
- **MoonAGY Studio Sidecar** inside Antigravity (App 2.0 / IDE, right pane) — the single UI
