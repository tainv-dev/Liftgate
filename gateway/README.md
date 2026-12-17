<p align="right">
  <strong>English</strong> · <a href="README.vi.md">Tiếng Việt</a>
</p>

# moonagy

[![CI](https://github.com/tainguyenwork9/Liftgate/actions/workflows/ci.yml/badge.svg)](https://github.com/tainguyenwork9/Liftgate/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/tainguyenwork9/Liftgate?sort=semver)](https://github.com/tainguyenwork9/Liftgate/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Stars](https://img.shields.io/github/stars/tainguyenwork9/Liftgate?style=social)](https://github.com/tainguyenwork9/Liftgate/stargazers)

A local gateway and Antigravity sidecar plugin by [moonio.vn](https://moonio.vn) that lets you run your own API keys, local LLMs (Ollama, LM Studio, vLLM, llama.cpp), and ChatGPT Subscription accounts (Free, Plus, or Pro) directly inside the official Google Antigravity App 2.0, IDE, and CLI.

Your custom models show up next to native Gemini and Claude models in the model picker, in both Orchestrator and Executor settings, and inside `/swarm`. Nothing in the Antigravity binary is patched, and everything stays on `127.0.0.1:24180`.

<p align="center">
  <img src="docs/images/moonagy-studio-usage.jpg" alt="Antigravity model picker with GPT-6-Luna thinking efforts on the left and MoonAGY Studio Usage tab showing Minimax, Qwen, and two ChatGPT OAuth accounts with live quota bars on the right" width="840" />
  <br />
  <em>Model picker with MoonAGY thinking efforts (left) and MoonAGY Studio Usage tab with live per-account ChatGPT quotas (right).</em>
</p>

## Account safety and Antigravity Terms

People ask about account risk before installing anything that talks to Antigravity, so here is where `moonagy` stands relative to Google Antigravity's official Additional Terms of Service ([antigravity.google/terms](https://antigravity.google/terms/)).

Section 6 of those terms covers Acceptable Use, Abuse, and Third-Party Wrappers. It bans external tools that extract or piggyback on Antigravity's Google OAuth tokens and quota from outside the official client. Google also notes that enforcement under Antigravity's terms is scoped to Antigravity / Gemini CLI / Code Assist access and does not touch your broader Google Account (Gmail, Drive, Photos, etc.).

`moonagy` runs in the opposite direction:

- You stay inside the official Antigravity App 2.0, IDE, or CLI. `Antigravity.app`, `app.asar`, and `language_server` are never modified, so official updates keep working normally.
- `moonagy` never reads, stores, or exports your Google OAuth tokens. Native Gemini and Claude requests go straight through with your normal Antigravity session.
- Instead of pulling Google quota out, `moonagy` brings your own external models in (your API keys, local GPUs, or your own ChatGPT accounts), which takes load off your Google quota.
- All traffic between Antigravity and `moonagy` stays on loopback (`127.0.0.1:24180`). Credentials live in a `0600` local file, prompt contents are never logged to disk, and `moonagy uninstall` reverts every setting using the `.moonagy.bak` backups created on install.

## What it supports

- Translates Antigravity's Gemini wire format to Anthropic Messages (`/v1/messages` with sliding prompt-cache breakpoints and adaptive thinking), OpenAI Chat Completions (`/v1/chat/completions`), and OpenAI Responses API (`/v1/responses`).
- Manages a multi-account ChatGPT Subscription pool via Codex OAuth (works on Free, Plus, and Pro) or `~/.codex/auth.json` import. Supports Fill-First and Round-Robin rotation with a sticky window to keep prompt caches warm, automatic cooldown on HTTP 429, and live per-account quota bars with reset countdowns.
- Exposes MoonAGY models in both Orchestrator and Executor slots (mix with native Gemini or Claude freely) and inside `/swarm`. Provider replay data stays in a bounded server-side `ReplayCache` instead of Gemini's `thoughtSignature` field, avoiding cross-model `INVALID_THOUGHT_SIGNATURE` 400 errors.
- Ships a 4-tab MoonAGY Studio sidecar (`Models`, `Usage`, `Connect`, `More`) styled from Antigravity's own host theme tokens (light and dark). Model switches in `Models` save and apply right away, and `Usage` shows per-provider requests, cache hit rate, latency, tokens, and live ChatGPT account quotas.
- Auto-detects local Ollama, LM Studio, vLLM, and llama.cpp servers, tests real tool calling (`Test tools` or `moonagy test-tools --json`), and exposes read-only MCP telemetry (`moonagy_status`, `moonagy_stats`, `moonagy_routes`).

## Screenshots

### Per-provider usage and live ChatGPT account quotas (`Usage` tab)

Click any provider (Minimax, Qwen, ChatGPT Subscription) to inspect requests, prompt cache hit rate, latency, tokens, and live per-account ChatGPT remaining quotas with reset countdowns.

<p align="center">
  <img src="docs/images/moonagy-studio-usage-gpt.png" alt="MoonAGY Studio Usage tab expanded on ChatGPT Subscription showing two connected ChatGPT accounts with 100% and 42% remaining quota bars and reset timers" width="560" />
</p>

### MoonAGY Studio (`Models` tab)

Native Antigravity theme, instant on/off switches, search, quick probe, and provider grouping without extra status clutter.

<p align="center">
  <img src="docs/images/moonagy-studio-models.png" alt="MoonAGY Studio Models tab showing Minimax, Qwen, and ChatGPT Subscription models with instant switches, Test, and Configure buttons" width="680" />
</p>

### Custom models in both Orchestrator and Executor settings

Pick any MoonAGY model (with thinking effort levels) for either the Orchestrator or Executor slot right alongside native Gemini and Claude models.

<p align="center">
  <img src="docs/images/orchestrator-executor.png" alt="Antigravity Orchestrator Settings with GPT-6-Luna High as Orchestrator and Qwen 4 Max High selected in Executor with thinking effort options" width="760" />
</p>

### Running custom models inside Antigravity Swarm

Use MoonAGY models such as `moonagy/gpt-6-luna` inside `/swarm` alongside native Orchestrator workers.

<p align="center">
  <img src="docs/images/swarm-moonagy.png" alt="Antigravity Swarm panel showing moonagy/gpt-6-luna coordinator running with gemini-pro-orchestrator-neon workers" width="720" />
</p>

## Install

**Linux / macOS:**

```bash
curl -fsSL https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.sh | bash
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.ps1 | iex
```

The installer downloads the latest [release binary](https://github.com/tainguyenwork9/Liftgate/releases/latest), verifies its SHA-256 checksum against `SHA256SUMS.txt` (aborting on mismatch unless `MOONAGY_SKIP_CHECKSUM=1` is set), registers the background user service (`systemd --user` on Linux, `LaunchAgent` on macOS, Startup launcher on Windows), installs the MoonAGY Studio plugin, and syncs Antigravity App 2.0, IDE, and CLI.

<details>
<summary>Build from source (Rust, via <a href="https://rustup.rs">rustup</a>)</summary>

**Linux / macOS:**

```bash
git clone https://github.com/tainguyenwork9/Liftgate.git && cd Liftgate/gateway
./install.sh              # or: make setup
```

**Windows (PowerShell):**

```powershell
git clone https://github.com/tainguyenwork9/Liftgate.git; cd Liftgate\gateway
.\install.ps1
```

</details>

## Using Claude

MoonAGY does not proxy Claude Pro/Max subscription tokens (or Claude Code logins) into Antigravity. Use Claude in one of these ways instead:

- **Antigravity's native Claude models:** they keep working as before; MoonAGY passes them through untouched.
- **Anthropic API key:** `moonagy add-provider --preset anthropic --api-key-env ANTHROPIC_API_KEY --sync` (or *Connect → Add API provider → Anthropic* in Studio).
- **OpenRouter:** `--preset openrouter --model anthropic/claude-sonnet-4.5`.
- **Amazon Bedrock or Google Vertex AI:** there is no built-in preset; run an OpenAI- or Anthropic-compatible proxy such as LiteLLM in front of them and add it with `--api openai-compatible` (or `anthropic-messages`) and its `--base-url`.

## Connect a provider

### Using MoonAGY Studio

1. Open the **MoonAGY Studio** panel inside Antigravity.
2. Go to **Connect** and pick one of:
   - **Add API provider:** choose a preset (OpenAI, OpenAI Responses, Anthropic, OpenRouter, DeepSeek, Groq, Together, Fireworks, Google AI Studio, Qwen, Z.ai/GLM, Kimi, Ollama, LM Studio), enter your Base URL and API key, then click **Fetch models** and **Test** / **Test tools**.
   - **Detect local:** scan localhost for running Ollama, LM Studio, vLLM, or llama.cpp servers.
   - **ChatGPT Sign-in:** click **+ Add account** (or **Import `~/.codex`**) and then **Fetch & add models**. Add multiple accounts if you want automatic rotation.
3. Click **Save & Apply**. Restart Antigravity only when the panel tells you on-disk settings changed.
4. Use **Models** for daily on/off toggles and **Usage** to check per-provider stats and live ChatGPT account quotas.

### Using the CLI (`--json` supported)

```bash
# Detect local Ollama / LM Studio / vLLM and sync to Antigravity
moonagy detect-local --add --sync --json

# Add an API provider without putting secrets in shell history
moonagy add-provider --preset openrouter --api-key-env OPENROUTER_API_KEY \
  --model anthropic/claude-sonnet-4.5 --sync --json

# Check tool-calling compatibility
moonagy test-tools --provider openrouter --model anthropic/claude-sonnet-4.5 --json

# Sign in with a ChatGPT account (Codex OAuth)
moonagy chatgpt login
moonagy chatgpt models --add --sync

# Verify gateway health, sync status, and live provider probes
moonagy doctor --json
```

Supported `--preset` values: `anthropic`, `openai`, `openai-responses`, `openrouter`, `deepseek`, `groq`, `together`, `fireworks`, `gemini`, `qwen`, `zai`, `kimi`, `ollama`, `lmstudio`, `chatgpt`.

## CLI commands

| Command | Purpose |
|---|---|
| `moonagy serve` | Run the local loopback gateway (`127.0.0.1:24180`) |
| `moonagy add-provider [flags]` | Add or update a provider and models non-interactively |
| `moonagy detect-local [--add] [--sync]` | Scan localhost for Ollama, LM Studio, vLLM, and llama.cpp |
| `moonagy test-tools --provider <id>` | Verify function calling against Antigravity's tool format |
| `moonagy chatgpt <login\|status\|models\|use\|logout>` | Manage ChatGPT OAuth accounts, pool rotation, and models |
| `moonagy agy [--model ...]` | Run an isolated `agy` CLI session routed through `moonagy` |
| `moonagy sync-antigravity [--remove] [--unlock-orchestrator]` | Apply or remove integration across App 2.0, IDE, and CLI; optionally unlock Orchestrator mode |
| `moonagy status` / `doctor [--json]` | Inspect live status, sync state, and upstream probe results |
| `moonagy install` / `uninstall [--purge]` | Install or remove the background service and integrations |
| `moonagy install-plugin` | Install or update the MoonAGY Studio Antigravity plugin |
| `moonagy mcp` | Start the read-only stdio MCP server (`moonagy_status`, `moonagy_stats`, `moonagy_routes`) |

## Optional MoonAGY Orchestrator support

Some Antigravity account tiers do not include a native Orchestrator model entry. This optional setting adds a MoonAGY-backed Orchestrator entry so configured MoonAGY models can be used for Orchestrator and Swarm workflows. **It is off by default**; when enabled, eligible MoonAGY models are placed first in the Orchestrator/Executor role lists. Native models already available in the account remain available for explicit selection.

Enable it (pick one):

- **MoonAGY Studio** → *Advanced* tab → toggle **Unlock Orchestrator mode (free tiers)** → *Save & Apply*, then restart Antigravity.
- **CLI**: `moonagy sync-antigravity --unlock-orchestrator` (use `--unlock-orchestrator=false` to disable; also available on `moonagy install`).
- **Config**: set `antigravity.unlockOrchestrator: true` in `~/.config/moonagy/config.json`.

When enabled:

- An enabled `gemini-pro-orchestrator` entry backed by your first orchestrator-role MoonAGY model is added to the catalog, so the **Orchestrator** row appears in the model picker and *Orchestrator Settings* becomes visible.
- MoonAGY models lead the `orchestrator-model-roles` lists, so **Orchestrator Model** and **Executor Model** silently default to your MoonAGY models — no manual pinning needed. You can still pin native or other MoonAGY models per slot in *Orchestrator Settings*.
- Requests for the placeholder name route to your orchestrator-role MoonAGY model.

When an eligible MoonAGY model is selected, inference is routed to its configured provider. `moonagy` does not read Google OAuth tokens, and MoonAGY inference does not consume Google model quota.

## Architecture

```mermaid
flowchart LR
    A["Antigravity App 2.0 / IDE / CLI"] -->|"Gemini wire"| B["moonagy (127.0.0.1:24180)"]
    A -->|"CloudCode / AICode"| C["Catalog + Orchestrator & Executor Roles"]
    B --> D["Guardrails + Smart Router"]
    D --> E["Protocol Translator + ReplayCache\n(Anthropic / OpenAI Chat / Responses)"]
    E -->|"HTTPS + SSRF guard"| F["Your API Keys / Local LLMs / ChatGPT Pool"]
    C -.->|"Direct OAuth passthrough"| G["Native Google / Claude / GPT"]
    B --> H["MoonAGY Studio (Models · Usage · Connect · More) + MCP"]
```

Technical details, security controls, and protocol invariants live in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/CROSS_PLATFORM.md](docs/CROSS_PLATFORM.md).

## Contributing

Bug reports, provider presets, protocol fixes, and UI improvements are welcome:

1. Fork the repository and create a branch from `main`.
2. Run `make lint test` (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`) before opening a pull request.
3. Keep pull requests focused and include tests for protocol, auth, or sync changes.

If you hit an issue with a specific provider or Antigravity version, open an issue with the output of `moonagy doctor --json` (it masks all API keys and tokens).

## Contributors

Thanks to [MinhBienK2](https://github.com/MinhBienK2) for contributing the opt-in Orchestrator/Executor support in [PR #1](https://moonio.vn/moonagy/pull/1).

## Distribution, author, and license

- **Author & maintainer:** [moonio.vn](https://moonio.vn) (`https://moonio.vn/moonagy`)
- **Distribution:** Prebuilt binaries for Linux, macOS, and Windows are published on [GitHub Releases](https://github.com/tainguyenwork9/Liftgate/releases) with `SHA256SUMS.txt`. You are free to use, modify, package, and redistribute `moonagy` under the terms of the MIT License (please retain the original copyright notice and license file).
- **License:** [MIT](LICENSE)
