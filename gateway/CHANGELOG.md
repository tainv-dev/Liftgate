# Changelog

All notable changes to **Liftgate** (named MoonAGY before 2.0) are documented here. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[SemVer](https://semver.org/).

## [2.0.5] - 2026-12-18

### Fixed
- Liftgate Studio did not load in 2.0.3 and 2.0.4: a stray quote in the
  wake-up badge broke the panel's whole script, so it stayed on
  "Connecting…". CI now checks the page script Studio actually serves
  (`scripts/check-studio.mjs`), not just `main.mjs`.
- **Advanced → Remove plugin from Antigravity** did nothing after you
  confirmed it.
- `POST /api/v1/plugin/uninstall` accepts an empty body (remove) and refuses
  malformed JSON instead of taking it as a removal.
- **Wake idle accounts now** with no ChatGPT accounts reports nothing to
  wake instead of a missing-model error.

## [2.0.4] - 2026-12-18

### Added
- Remove the Liftgate Studio plugin without uninstalling Liftgate:
  `liftgate uninstall-plugin`, or **Advanced → Remove plugin from
  Antigravity** in Studio. It also clears Antigravity's plugin, sidecar and
  project records, including the old MoonAGY plugin's. While Antigravity
  holds the plugin folder (Windows), the removal stays pending and the
  gateway finishes it once Antigravity closes; `install-plugin` cancels it.
  `POST /api/v1/plugin/uninstall` (`{"cancel": true}` to cancel).

### Changed
- `liftgate uninstall --purge` removes the plugin the same way, so the
  Antigravity records go too.

## [2.0.3] - 2026-12-18

### Added
- Optional ChatGPT wake-up (off by default; Studio → Connect → OAuth mode &
  pool strategy). A 5-hour session window only starts at an account's first
  request; when an account's window is unused, the gateway sends one tiny
  request so its reset countdown starts now. Checked every 5 minutes; a
  running window is not checked again before it resets. The request uses
  the smallest catalog model by name (Spark skipped: it has its own limit)
  at its lowest effort, or the model chosen in Studio.
  `POST /api/v1/chatgpt/wake` runs the check once.

### Changed
- `POST /api/v1/chatgpt/pool` applies a partial update: fields left out keep
  their stored value.

## [2.0.2] - 2026-12-18

### Added
- `liftgate stop` stops the gateway cleanly (`POST /api/v1/shutdown`, same
  loopback and cross-site checks as the rest of the admin API).
  `liftgate uninstall` now also stops a running gateway.
- `sync-antigravity --remove --ide-only` restores only Antigravity IDE's
  routing.
- Studio's Sync panel lists thinking levels the model picker cannot show
  when the enabled models need more than its 32 slots.
- `liftgate doctor` shows where the Windows routing variables point.

### Changed
- **Windows routing follows the gateway's lifetime.** `liftgate serve` sets the
  routing variables when it starts (if Antigravity was synced) and removes them
  when it stops cleanly, so Antigravity started while Liftgate is stopped uses
  its own backend. The sign-in launcher restarts a crashed gateway; if it keeps
  crashing on start, or `liftgate.exe` was deleted without `liftgate
  uninstall`, the launcher removes the variables.
- The routing variables are written through the registry API instead of
  PowerShell, and a failure there is reported as a warning: the models are
  still synced into Antigravity's settings.
- The IDE extension (1.0.1)'s master switch restores only the IDE's routing,
  and keeps the gateway running while the Desktop App uses it. Stopping the
  gateway from the extension no longer kills `liftgate mcp` processes, and
  starting it goes through the sign-in launcher so crashes are restarted.
- Usage records the reasoning effort actually sent (e.g. `max` when Ultra was
  picked), and none for models without reasoning.
- Releases: one platform's build failure no longer blocks the release (the
  others are published and the missing one is noted), both macOS binaries are
  built on one runner, and the workflows use the Node 24 versions of their
  actions.

### Fixed
- `get.ps1` and `install.ps1` could not replace `liftgate.exe` while the
  gateway or Antigravity's `liftgate mcp` was running. They now stop the
  gateway cleanly and move the old file aside.
- `install-plugin` failed while Antigravity was running (its Studio sidecar
  holds the plugin folder). It now updates the files in place and asks for a
  restart of Antigravity.

## [2.0.1] - 2026-12-18

### Changed
- **Antigravity works without a special shortcut on Windows.** Like MoonAGY,
  `liftgate install --sync` writes `CLOUD_CODE_URL`, `GOOGLE_GEMINI_BASE_URL`,
  `AICODE_ENDPOINT_URL` and a placeholder `GEMINI_API_KEY` to the User
  environment, so Antigravity started from the taskbar, desktop or Start Menu
  uses Liftgate. Values the user set are never overwritten, and
  `liftgate uninstall` / `sync-antigravity --remove` remove only Liftgate's.
  The "Antigravity (Liftgate)" shortcut is removed; `launch-antigravity.cmd`
  is still written for starting Antigravity by hand.
- The IDE extension no longer clears those variables on start.

### Fixed
- Choosing **Ultra** failed with HTTP 400 `invalid_value`: ChatGPT lists
  `ultra` and `persistent`, but they are Codex app modes (task delegation,
  long-running work) and the backend rejects them as `reasoning.effort`. They
  are now sent as `max`, and Ultra is no longer offered in the picker.
- Models no longer disappear from the Antigravity picker when the catalog
  runs out of slots (32): every model gets one entry first, then extra thinking
  levels are shared out, dropping the levels furthest from each model's
  default. Before, the last models were cut to one level or left out.

## [2.0.0] - 2026-12-18

### Changed
- **Renamed MoonAGY to Liftgate**: binary `liftgate`, config folder
  `liftgate`, plugin and Studio "Liftgate Studio", IDE extension `liftgate-ide`,
  Start Menu shortcut "Antigravity (Liftgate)". The first run moves the
  `moonagy` settings folder (providers, ChatGPT accounts, metrics) and removes
  the old binary, background service, plugin and shell hooks.
- **Rewritten in Rust** (single binary: `tokio` + `axum`, `reqwest`/rustls,
  `clap`). CLI flags, config format, admin API and plugin are unchanged; the
  Antigravity plugin is embedded with `include_dir!`. Build with
  `cargo build --release`; CI and releases moved to the repository root.
- **No global environment variables.** The Windows installers and IDE
  extension no longer write `CLOUD_CODE_URL`, `GOOGLE_GEMINI_BASE_URL`,
  `AICODE_ENDPOINT_URL` or `GEMINI_API_KEY` to the User environment. Antigravity
  is routed by `launch-antigravity.cmd` (variables for that process only) and
  the IDE by its own settings; copies left by older versions are removed
  only while they still hold MoonAGY's values.
- The IDE extension's master switch now restores the IDE's default routing
  with `sync-antigravity --remove` instead of clearing global variables.

### Added
- `gpt-6.3-astra` defaults (272K context, `low` default effort, efforts up to
  `persistent`) in `chatgpt models`, `add-provider` and Studio quick-add.
- **Max** and **Ultra** levels in the Antigravity model picker; grouped models
  now select their own default effort instead of always High.
- `liftgate chatgpt usage [--force]`.
- The gateway reloads its config file within a second when another process
  (the CLI, an editor) changes it, and saving from Studio no longer overwrites
  those changes.

### Fixed
- The circuit breaker's half-open probe slot is released when the client
  disconnects mid-request or mid-stream, so a provider can recover.
- `chatgpt models` no longer defaults unknown models to their most expensive
  effort level.
- Refreshing ChatGPT models (`chatgpt models --add`, Studio's *Fetch & add
  models*) keeps your on/off and other per-model settings and adds new models
  such as `gpt-6.3-astra`.
- Liftgate Studio buttons that did nothing inside Antigravity's sandboxed side
  pane now work: removing a model or provider, signing out a ChatGPT account
  and *Remove integration* ask in an in-page dialog instead of the blocked
  `confirm()`, and *Copy* falls back when the clipboard API is denied. The
  routing pipeline chips now jump to their settings.
- Installing the plugin replaces it in one step, so a plugin locked by a
  running Antigravity is left intact instead of half-deleted.

## [1.3.0] - 2026-12-02

### Added
- **Usage tab with per-provider breakdown and live ChatGPT account quotas**:
  expandable provider cards (requests, errors, cache hit rate, latency/TTFT,
  token totals, per-model breakdown), persistent per-account telemetry
  (`byAccount` with automatic backfill from recent history), and
  `GET`/`POST /api/v1/chatgpt/usage` querying ChatGPT's
  `/backend-api/wham/usage` endpoint with 60s caching, 401 refresh retry, and
  dynamic window labels (5h, 7d, 30d) plus reset countdowns.
- **ChatGPT multi-account pool & Codex OAuth**: Free/Plus/Pro support via
  Codex OAuth and `~/.codex/auth.json` import, Fill-First and Round-Robin
  (sticky window) rotation, automatic cooldowns on HTTP 429, and account
  reordering/enable controls.
- **Server-side `ReplayCache`**: bounded, TTL-expiring, thread-safe in-memory
  cache for Anthropic thinking signatures and official OpenAI Responses
  encrypted reasoning prefixes (zero disk persistence).
- **Accurate `settingsChanged` sync status**: `ApplySync` and `RemoveSync`
  compare on-disk bytes before writing CLI, IDE, and desktop hook files so
  MoonAGY Studio only suggests restarting Antigravity when settings actually
  changed.
- **Bilingual documentation**: refreshed `README.md` and new Vietnamese
  `README.vi.md` with updated screenshots (Usage, Models, Orchestrator &
  Executor, Swarm) and Antigravity Additional Terms Section 6 clarity.

### Changed
- **MoonAGY Studio UX overhaul**: host-native Antigravity theme tokens via
  `/preload.js` (automatic light/dark sync), 4-tab layout
  (`Models`, `Usage`, `Connect`, `More`), quiet live status header (removed
  permanent green Ready banner), immediate auto-apply on model toggles,
  offline recovery guidance, and progressive `<details>` disclosure in
  `Connect`.
- **Removed OMP dependency**: removed `sync-omp`, `/api/v1/import/omp`, and
  OMP UI references; existing configs are migrated automatically from
  `source: "omp"` to `"manual"` without losing providers, models, or keys.

### Fixed
- **Cross-model `HTTP 400 INVALID_THOUGHT_SIGNATURE`**: stopped emitting
  MoonAGY-synthetic signatures on the Gemini wire (always emitting
  `PlaceholderThoughtSignature` and keeping replay state server-side), gated
  Responses prefix caching to official endpoints with non-empty
  `encrypted_content`, and added a fail-open Cloud Code / AICode passthrough
  sanitizer for legacy transcripts.
- **Service installer diagnostics**: `systemctl --user` and `launchctl`
  failures during `install` now surface actionable errors instead of being
  silently ignored.

## [1.2.0] — 2026-12-01

### Added
- **ChatGPT Subscription (OAuth)** — use your ChatGPT Plus/Pro plan in
  Antigravity with no separate API billing: `moonagy chatgpt
  login/status/models/use/logout` or "Sign in with ChatGPT" in MoonAGY Studio.
  PKCE S256 + OIDC with strict ID-token verification (iss/aud/azp/nonce/exp,
  JWKS host pinning, RSA ≥ 2048), multi-account `0600` vault, automatic
  token refresh, best-effort revocation on logout.
- **OpenAI Responses API** — third native dialect (`/v1/responses`) with
  streaming, tool calling, reasoning summaries and encrypted reasoning
  replay across turns (`--preset openai-responses`).
- **Agent-friendly CLI** — `add-provider`, `detect-local`, `test-tools`,
  `doctor` all support non-interactive `--json`; `moonagy agy` launches an
  isolated CLI session routed through the gateway.
- **Test Tools probe** — verify function-calling compatibility before
  relying on a model for agent loops (CLI, dashboard, sidecar).
- **Detect Local** — 1-click discovery of Ollama / LM Studio / vLLM /
  llama.cpp runtimes.
- **Executor + Orchestrator slots** — MoonAGY models are injected into both
  `orchestrators` and `executors` with per-model `roles` filters.
- MoonAGY Studio: ChatGPT account panel, live sign-in progress, Responses API
  and OAuth options; dashboard parity.

### Fixed
- **Circuit breaker**: half-open probes are released on every terminal
  outcome (non-retryable 4xx, client cancellation) plus a 10-minute probe
  timeout — providers can no longer get stuck out of failover rotation.
- **OpenAI-compatible streaming**: mid-stream `{"error":…}` events and
  error bodies on HTTP 200 now surface as errors instead of a silent
  truncated STOP; streams with zero valid chunks fail loudly.
- **Settings sync**: cross-process file lock + mutex around App 2.0 / IDE /
  CLI sync prevents lost updates; a failed backup aborts the write.
- **ChatGPT OAuth hardening**: non-blocking sign-in with status polling
  (fixes IDE proxy timeout), refresh-and-retry once on upstream 401 with
  concurrent-refresh dedupe, `earliest_refresh_at` respected, fsync before
  token-file rename, CSPRNG failures abort the flow.
- DeepSeek `prompt_cache_hit_tokens` counted as cache reads.
- Gemini action-path parsing for model IDs containing `models/`
  (e.g. Fireworks `accounts/.../models/...`).
- Provider base URLs with `/v2`…`/v4`, `/v1beta`, `/openai` suffixes build
  correct endpoint URLs.

### Security
- **Installers fail closed**: SHA-256 verification aborts on missing or
  mismatched checksums; explicit opt-out via `MOONAGY_SKIP_CHECKSUM=1`
  with loud warnings. Pinned versions build from the pinned tag; exact
  checksum filename matching on Windows.

## [1.0.1] — 2026-11-30

- Baseline public release: Anthropic Messages + OpenAI Chat Completions
  translation, MoonAGY Studio sidecar, MCP telemetry, CloudCode catalog
  injection, loopback-only security model.

[2.0.5]: https://github.com/tainv-dev/Liftgate/compare/v2.0.4...v2.0.5
[2.0.4]: https://github.com/tainv-dev/Liftgate/compare/v2.0.3...v2.0.4
[2.0.3]: https://github.com/tainv-dev/Liftgate/compare/v2.0.2...v2.0.3
[2.0.2]: https://github.com/tainv-dev/Liftgate/compare/v2.0.1...v2.0.2
[2.0.1]: https://github.com/tainv-dev/Liftgate/compare/v2.0.0...v2.0.1
[2.0.0]: https://github.com/tainv-dev/Liftgate/releases/tag/v2.0.0
[1.3.0]: https://moonio.vn/moonagy/compare/v1.2.0...v1.3.0
[1.2.0]: https://moonio.vn/moonagy/compare/v1.0.1...v1.2.0
[1.0.1]: https://moonio.vn/moonagy/releases/tag/v1.0.1
