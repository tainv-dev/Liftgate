# Liftgate

**English** · [Tiếng Việt](./README.vi.md)

Liftgate is a local gateway and Antigravity plugin that lets you use your own models inside the official Google Antigravity App 2.0, IDE and CLI: API keys (OpenAI, Anthropic, OpenRouter, DeepSeek and more), local LLMs (Ollama, LM Studio, vLLM, llama.cpp) and your ChatGPT subscription (Free, Plus, Pro or Team).

Your models appear in Antigravity's model picker next to the native Gemini and Claude models, with their own thinking levels. They also work as Orchestrator or Executor and inside `/swarm`. Antigravity itself is never patched, and all traffic stays on `127.0.0.1:24180`.

Liftgate 2.0 is a Rust rewrite of [MoonAGY](https://moonio.vn/moonagy). Upgrading from MoonAGY moves your settings automatically.

<p align="center">
  <img src="./docs/images/liftgate-model-picker.jpg" alt="Antigravity model picker listing GPT-6.3-Astra, GPT-6.2-Astra, GPT-6.2-Sol and a DeepSeek model from Liftgate next to Gemini and Claude, with the thinking-effort submenu Low, Medium, High, Extra and Max open" width="460" />
</p>

| Liftgate Studio: turn models on and off | Liftgate Studio: usage, cache and quotas |
| :---: | :---: |
| <img src="./docs/images/liftgate-studio-models.jpg" alt="Liftgate Studio Models tab with DeepSeek, ChatGPT Subscription and XingChi providers, each model with an on/off switch, Test and Configure" width="420" /> | <img src="./docs/images/liftgate-studio-usage.jpg" alt="Liftgate Studio Usage tab showing 373 requests, a 95.8% cache hit rate, per-provider rows, the context window bar and a 24-hour traffic chart" width="420" /> |

## What it does

- **Speaks every common API.** Antigravity's Gemini requests are translated to Anthropic Messages (with prompt caching and adaptive thinking), OpenAI Chat Completions or the OpenAI Responses API.
- **Brings in your ChatGPT subscription.** Sign in with Codex OAuth or import `~/.codex/auth.json`. Several accounts can share the load (fill-first or round-robin, with cooldown on HTTP 429), and Studio shows each account's live 5-hour and weekly quota. An optional wake-up (off by default) starts an unused account's 5-hour window with one tiny request on a small model, so its reset countdown begins right away.
- **Knows the models.** Known models get the right context window and thinking levels automatically. For example, `gpt-6.3-astra` gets 272K context and Low to Max in the picker. ChatGPT's Ultra and Persistent are Codex app modes (task delegation, long-running work), not separate reasoning efforts, so Liftgate sends them as Max. New models your account gains are added with **Fetch & add models**, and the models you switched off stay off.
- **Liftgate Studio inside Antigravity.** A side panel with five tabs:
  - **Models:** turn each model on or off.
  - **Usage:** requests, cache hit rate, latency, tokens, cost estimate and quotas.
  - **Connect:** add providers and ChatGPT accounts.
  - **More:** activity, routing and integration.
  - **Advanced:** Orchestrator unlock and removing the plugin.
- **Finds local runtimes and tests them.** Liftgate scans for Ollama, LM Studio, vLLM and llama.cpp, and checks that tool calling really works (**Test tools**).
- **Shares data with agents through MCP.** Read-only MCP tools (`liftgate_status`, `liftgate_stats`, `liftgate_routes`) give agents live gateway data.

## Account safety and the Antigravity Terms

Section 6 of [Antigravity's Additional Terms](https://antigravity.google/terms/) bans tools that pull Antigravity's Google OAuth tokens or quota out of the official client. Liftgate works the other way round:

- You keep using the official Antigravity App, IDE or CLI. `Antigravity.exe`, `app.asar` and `language_server` are never modified, so updates keep working.
- Liftgate never reads, stores or sends your Google OAuth tokens. Native Gemini and Claude requests pass through untouched with your normal Antigravity session.
- Liftgate brings your own models in, so it adds capacity instead of using up Google quota.
- Traffic stays on loopback. Credentials live in a local file readable only by you, and prompts are never written to disk. `liftgate uninstall` restores every setting from the `.liftgate.bak` backups made on install.

## Install

### Windows, from source

You need [Rust](https://rustup.rs). Node.js is only needed for the optional Antigravity IDE extension.

```powershell
git clone https://github.com/tainguyenwork9/Liftgate.git
cd Liftgate
powershell -ExecutionPolicy Bypass -File .\scripts\build-and-install.ps1
```

This does the following:

- Builds `liftgate.exe` into `%LOCALAPPDATA%\liftgate\bin`.
- Starts the gateway at sign-in (`Startup\liftgate.vbs`) and restarts it if it crashes.
- Syncs your models into Antigravity.
- Installs the Liftgate Studio plugin and the IDE extension.
- Points Antigravity at the gateway through your User environment (`CLOUD_CODE_URL`, `GOOGLE_GEMINI_BASE_URL`, `AICODE_ENDPOINT_URL`, and a placeholder `GEMINI_API_KEY`), as MoonAGY did.

Then restart Antigravity the way you always do (taskbar, desktop or Start Menu); no special shortcut is needed. Values you set yourself for these variables are never overwritten, and `liftgate uninstall` removes only the ones Liftgate wrote. Antigravity IDE reads its routing from its own settings.

The variables are set only while the gateway runs. `liftgate stop` removes them, so Antigravity started afterwards uses its own backend; the next `liftgate serve` (or sign-in) sets them again. If the gateway keeps crashing on start, or `liftgate.exe` is deleted without `liftgate uninstall`, the sign-in launcher removes them too.

> Because the variables are user-wide, other programs that read them also see them while the gateway runs. Programs that use `GOOGLE_GEMINI_BASE_URL` (for example the Gemini CLI) go through Liftgate. Programs that read only `GEMINI_API_KEY` get the placeholder `liftgate-local`, which Google rejects. If you have your own Gemini API key, set `GEMINI_API_KEY` to it: Liftgate keeps it and Antigravity still works.

> Run the installer from a normal PowerShell or Windows Terminal window. Some packaged apps (for example terminals inside Microsoft Store apps) redirect writes to `AppData` into a private folder. If you install from one of those, Windows cannot find `liftgate.exe` at sign-in.

### Linux and macOS, from source

```bash
git clone https://github.com/tainguyenwork9/Liftgate.git && cd Liftgate/gateway
./install.sh              # or: make setup
```

On Linux the gateway runs as a systemd user service; on macOS it runs as a LaunchAgent.

### Prebuilt binaries

Install or update without a toolchain from the [latest release](https://github.com/tainguyenwork9/Liftgate/releases/latest). The script checks the SHA-256 checksum and can update a running Liftgate:

```powershell
irm https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.ps1 | iex
```

```bash
curl -fsSL https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.sh | bash
```

### Upgrading from MoonAGY

Install Liftgate as above. The first run does the following:

- Moves your settings and ChatGPT accounts from the `moonagy` folder to `liftgate`.
- Removes the old `moonagy` binary, background service, Antigravity plugin and shell hooks.
- Rewrites the model entries Antigravity gets from the gateway, so the same models keep working under the new name.

#### What changed from MoonAGY

Everything MoonAGY 1.3 did still works, with the same config format, admin API and CLI flags. The main differences:

| | MoonAGY 1.3 (Go) | Liftgate 2.0 (Rust) |
|---|---|---|
| `gpt-6.3-astra` | Hidden by ChatGPT (old Codex client version) | Listed, with its context and thinking levels |
| Highest thinking level | Extra (`xhigh`) | **Max**; Ultra and Persistent are sent as Max instead of failing |
| More models than the picker's 32 slots | The last models were cut | Every model keeps an entry; Studio lists the levels left out |
| Windows routing | Variables stayed set when the gateway was down | Set only while the gateway runs; `liftgate stop` restores Antigravity's own backend |
| Gateway crash | Stayed down | Restarted by the sign-in launcher |
| Plugin update with Antigravity open | Failed on locked files | Updated in place |
| Removing only the plugin | Only with `uninstall --purge` (which also deletes your settings) | `liftgate uninstall-plugin` or a button in Studio |
| ChatGPT accounts | Pool and quotas | Also `chatgpt usage` and the optional wake-up |
| Config edited outside Studio | Needed a gateway restart | Picked up within a second |

## Connect a provider

### In Liftgate Studio

1. In Antigravity, open **Plugins → liftgate → Liftgate Studio → Open in Side Pane**.
2. Go to **Connect** and use one of these:
   - **Add API provider:** pick a preset, enter the base URL and API key, then use **Fetch** to choose models and **Test** or **Test tools** to check them.
   - **Detect local:** finds Ollama, LM Studio, vLLM or llama.cpp running on this machine.
   - **ChatGPT Sign-in:** **+ Add account** (or **Import ~/.codex**), then **Fetch & add models**. Add more accounts for automatic rotation.
3. Click **Save & Apply**. If a new model does not show up in Antigravity's picker, click the refresh icon at the top of the picker.
4. Day to day, use **Models** to switch models on or off and **Usage** to watch usage and quotas.

### From the command line (`--json` everywhere)

```bash
# Find local runtimes and add them to Antigravity
liftgate detect-local --add --sync

# Add an API provider without putting the key in shell history
liftgate add-provider --preset openrouter --api-key-env OPENROUTER_API_KEY \
  --model anthropic/claude-sonnet-4.5 --sync

# Check that tool calling works
liftgate test-tools --provider openrouter --model anthropic/claude-sonnet-4.5

# Sign in with ChatGPT and add (or refresh) its models
liftgate chatgpt login
liftgate chatgpt models --add --sync

# Check everything: config, accounts, Antigravity sync and live probes
liftgate doctor
```

Presets are `anthropic`, `openai`, `openai-responses`, `openrouter`, `deepseek`, `deepseek-v4`, `groq`, `together`, `fireworks`, `gemini`, `qwen`, `zai`, `kimi`, `ollama`, `lmstudio` and `chatgpt`.

The gateway picks up changes to its config file within a second, so commands like the ones above apply without a restart.

## Using Claude

Liftgate does not route Claude Pro or Max subscriptions (or Claude Code logins) into Antigravity. Use Claude in one of these ways:

- **Antigravity's own Claude models:** keep working as before. Liftgate passes them through untouched.
- **Anthropic API key:** `liftgate add-provider --preset anthropic --api-key-env ANTHROPIC_API_KEY --sync`, or **Connect → Add API provider → Anthropic** in Studio.
- **OpenRouter:** `--preset openrouter --model anthropic/claude-sonnet-4.5`.
- **Amazon Bedrock or Google Vertex AI:** put an OpenAI- or Anthropic-compatible proxy such as LiteLLM in front, then add it with `--api openai-compatible` (or `anthropic-messages`) and its `--base-url`.

## Commands

| Command | What it does |
|---|---|
| `liftgate serve` / `liftgate stop` | Run the gateway on `127.0.0.1:24180`, or stop it |
| `liftgate add-provider` | Add or update a provider and its models |
| `liftgate detect-local [--add] [--sync]` | Find Ollama, LM Studio, vLLM and llama.cpp on this machine |
| `liftgate test-tools --provider <id>` | Check that a model handles Antigravity's tool calls |
| `liftgate chatgpt <login\|import-codex\|status\|models\|usage\|pool\|enable\|disable\|reset-cooldown\|use\|logout>` | Manage ChatGPT accounts, quotas, rotation and models |
| `liftgate agy [--model …]` | Start an `agy` CLI session that goes through Liftgate |
| `liftgate sync-antigravity [--remove [--ide-only]] [--unlock-orchestrator]` | Add or remove Liftgate in Antigravity App, IDE and CLI (`--ide-only`: only the IDE) |
| `liftgate status` / `liftgate doctor` | Show live status, or run the full health check |
| `liftgate install` / `liftgate uninstall [--purge]` | Install or remove the background service and integration |
| `liftgate install-plugin` / `liftgate uninstall-plugin` | Install, update or remove the Liftgate Studio plugin |
| `liftgate mcp` | Run the read-only MCP server |

## Removing the Studio plugin

To take Liftgate Studio (the panel, MCP server, rules and skill) out of Antigravity while keeping the gateway and its routing:

- **Studio:** **Advanced → Remove plugin from Antigravity**. While Antigravity is open (Windows keeps the plugin folder in use) the removal waits, and the gateway finishes it once you close Antigravity. **Keep the plugin** cancels it.
- **CLI:** `liftgate uninstall-plugin`.

Either way also clears Antigravity's records of the plugin, including those left by the old MoonAGY plugin. `liftgate install-plugin` brings it back. To remove Liftgate completely, use `liftgate uninstall --purge` or `scripts\uninstall.ps1`.

## Optional: Orchestrator on free tiers

Some Antigravity tiers have no Orchestrator model. Liftgate can add one backed by your own model. **It is off by default.**

Turn it on in one of these places:

- **Studio:** **Advanced → Unlock Orchestrator mode**, then **Save & Apply** and restart Antigravity.
- **CLI:** `liftgate sync-antigravity --unlock-orchestrator`. Use `--unlock-orchestrator=false` to turn it off.

Once it is on:

- An **Orchestrator** entry appears in the model picker. It is backed by your first model that has the orchestrator role.
- Your Liftgate models come first in the Orchestrator and Executor lists.
- You can still pick native models in *Orchestrator Settings*.

## Troubleshooting

- **"Windows Script Host … liftgate.vbs … The system cannot find the file specified" at sign-in.** Windows cannot see `liftgate.exe`. This usually means it was installed from a packaged app's terminal. Run the installer again from a normal PowerShell window.
- **A model is missing from the picker.** Check that it is switched on in Studio's **Models** tab, then click the refresh icon at the top of Antigravity's model picker.
- **A thinking level is missing from the picker.** Antigravity has 32 slots for custom models. With many models enabled, Liftgate leaves out the levels furthest from each model's default, and Studio lists them under **More → Integration**. Switch off models you do not use.
- **An old "MoonAGY Studio" tab is still open.** Close the tab. To clear what Antigravity remembers about the old plugin, run `liftgate uninstall-plugin` and then `liftgate install-plugin`.
- **"The plugin files were updated in place; restart Antigravity".** Antigravity was open during the update. Restart it to load the new Studio.
- **Antigravity cannot reach its backend.** Run `liftgate doctor`. If the gateway is offline, start it with `liftgate serve`, or run `liftgate stop` so Antigravity uses its own backend, then restart Antigravity.
- **Anything else.** Run `liftgate doctor`. It checks the config, ChatGPT accounts and Antigravity sync, and sends a short test request to each provider. The output never shows API keys or tokens, so it is safe to paste into an issue.

## How it works

```mermaid
flowchart LR
    A["Antigravity App / IDE / CLI"] -->|"Gemini requests"| B["Liftgate (127.0.0.1:24180)"]
    A -->|"Model catalog"| C["Catalog with Liftgate models + roles"]
    B --> D["Guardrails + router"]
    D --> E["Translator + replay cache\n(Anthropic / OpenAI Chat / Responses)"]
    E -->|"HTTPS, SSRF-checked"| F["Your API keys / local LLMs / ChatGPT accounts"]
    C -.->|"Untouched"| G["Native Gemini / Claude / GPT"]
    B --> H["Liftgate Studio + MCP"]
```

## Contributing

1. Fork the repository and branch from `main`.
2. In `gateway/`, run `make lint test` (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`).
3. Keep pull requests focused, and add tests for protocol, auth or sync changes.

When you report a problem with a provider or an Antigravity version, include the output of `liftgate doctor --json`.

## Credits and license

Liftgate is maintained by [tainguyenwork9](https://github.com/tainguyenwork9). It started as a Rust rewrite of MoonAGY by [moonio.vn](https://moonio.vn). The opt-in Orchestrator/Executor support was first contributed to MoonAGY by [MinhBienK2](https://github.com/MinhBienK2).

Released under the [MIT License](./LICENSE).
