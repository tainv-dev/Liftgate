# Architecture & Security Design

`liftgate` is a single Rust binary (edition 2024; `tokio` + `axum` server, `reqwest` with rustls for upstreams, `clap` CLI). Source layout under `gateway/src/`:

| Module | Role |
|---|---|
| `main.rs`, `cli/` | CLI entry point and subcommands; the Antigravity plugin is embedded with `include_dir!` (`cli/plugin.rs`) |
| `server/` | Loopback HTTP server: Gemini wire proxy (`proxy.rs`), admin API (`api.rs`), CloudCode/AICode interception (`cloudcode.rs`) |
| `router/` | Smart routing (`mod.rs`) and guardrails + circuit breaker (`breaker.rs`) |
| `protocol/` | Gemini ⇄ Anthropic / OpenAI Chat / OpenAI Responses translation, SSE, `ReplayCache` |
| `auth/` | ChatGPT sign-in (Codex OAuth, SIWC), account pool, usage/quota |
| `antigravity/` | App 2.0 env hook / Windows launcher, CLI and IDE settings sync, background service, MCP server |
| `config/`, `telemetry.rs` | `0600` config vault with validation, masked secrets; telemetry store |


## 1. Request Pipeline

### A. Gemini Wire Proxy (`/v1beta/*`, `/v1/*`, `/models/*`)

1. **Ingress (`server/proxy.rs`)**: reads bounded request bodies (up to 32 MB for multimodal payloads). `:countTokens` is estimated locally without hitting upstream providers.
2. **Guardrails (`router/breaker.rs`)**:
   - Enforces a sliding 60-second rate limit (`MaxRequestsPerMinute`) and concurrency cap (`MaxConcurrent`).
3. **Smart Router (`router/mod.rs`)**:
   - **Background Guard**: detects non-interactive utility requests (no tools/media, small prompt size, e.g., title generation or `/compact` summaries) and routes them to `BackgroundModel` at `minimal` effort.
   - **Direct Lookup**: resolves `provider/model`, `alias`, or `id` (including optional `@effort` suffix).
   - **Tier Routing**: maps explicit tier aliases (`flash`, `flash_lite`, `pro`, `liftgate-fast`, `liftgate-pro`) and `gemini-*` prefixes.
   - **Multimodal Reroute**: automatically upgrades text-only targets to `MultimodalModel` when images or video parts are present.
   - **Fallback & Half-Open Breaker**: orders fallback targets preferring closed breakers or a single half-open probe slot.
4. **Protocol Translation (`protocol/`)**:
   - **Anthropic Messages** (`translate_req.rs`, `translate_resp.rs`, `sanitize.rs`):
     - Normalizes JSON Schema from either `parameters` or `parametersJsonSchema` (including Gemini string-encoded integer keywords such as `minItems`/`maxLength`), strips `$schema`, and enforces top-level `type: "object"`.
     - Merges adjacent same-role turns, routes `FunctionResponse` to `role: "user"`, orders `thinking` blocks before `tool_use`, clamps `temperature` to `[0, 1]`, and ensures `budget_tokens < max_tokens`.
     - Runs `sanitize_tool_pairs` and `neutralize_degraded_tool_calls` to strip/repair orphaned tool history caused by context compaction.
     - Places sliding `ephemeral` cache breakpoints within Anthropic's 4-breakpoint limit.
   - **OpenAI Chat Completions** (`openai.rs`):
     - Translates unary and streaming `/v1/chat/completions`, `reasoning_effort`, enforces tool-call/result pairing (`sanitize_openai_messages`), preserves explicit notices for non-image media/files, reads both `prompt_tokens_details.cached_tokens` and DeepSeek `prompt_cache_hit_tokens`, and emits streamed tool calls sorted by index.
   - **OpenAI Responses API & ChatGPT Subscription OAuth** (`responses.rs`, `replay_cache.rs`, `auth/`):
     - Translates unary and streaming `/v1/responses` with `instructions`, `input` items, `reasoning.effort`, `prompt_cache_key`, and encrypted reasoning replay stored server-side in `ReplayCache` (emitting only `PLACEHOLDER_THOUGHT_SIGNATURE` on the Gemini wire — see Section 4 below).
     - For `chatgpt-oauth` (`auth.openai.com` PKCE + OIDC/JWKS verification), routes system prompts into a leading `developer` message, omits unsupported `max_output_tokens`, and refreshes tokens automatically with `0600` persistence.

### B. CloudCode & AICode Interception (`server/cloudcode.rs`)

- Only three metadata endpoints are augmented so Antigravity displays Liftgate models alongside native models without binary patching:
  - `POST /v1internal:fetchAvailableModels` → `inject_models_into_catalog` (sets `recommended: true` and pads catalog `maxTokens` with Antigravity's 40K host output reserve)
  - `POST /v1internal:listExperiments` → `inject_roles_into_experiments` (injects Liftgate models into both `orchestrators` and `executors`, respecting per-model `roles` filters)
  - `GET /v1alpha:fetchConfig` (AICode Mendel) → `inject_roles_into_ai_code_config`
- All other CloudCode/AICode traffic—including every prompt sent to native Google/Claude/GPT models—is forwarded via `passthrough` with the session's own OAuth headers. On `POST` `:generateContent`, `:streamGenerateContent`, and `:countTokens`, `sanitize_request_body` strips only legacy Liftgate-synthetic `thoughtSignature` markers (fail-open; genuine native Google signatures and untouched bodies pass through byte-for-byte).

### B2. Three Integration Surfaces (`antigravity/`)

Antigravity ships as three separate products; `apply_sync` enables all detected ones, and `remove_sync` reverses only what liftgate owns:

| Surface | Mechanism | Files touched |
|---|---|---|
| **Desktop App 2.0** | Fail-safe shell env hook injects `CLOUD_CODE_URL` / `GOOGLE_GEMINI_BASE_URL` / `AICODE_ENDPOINT_URL` only when `ANTIGRAVITY_RESOLVING_ENVIRONMENT=1` and `/healthz` responds; scrubs them in child terminals | `env.sh` + login/interactive RC marker block; on Windows the same variables in the User environment (never overwriting the user's own values), set while the gateway runs and removed on a clean stop or by the sign-in launcher when the gateway cannot run, plus a `launch-antigravity.cmd` launcher (`envhook.rs`, `winenv.rs`) |
| **CLI (`agy`)** | `customModelsConfig.customModels` entries with `gemini-api://http://127.0.0.1:<port>/models/<id>` names | `~/.gemini/antigravity-cli/settings.json` (`antigravity/mod.rs`) |
| **Antigravity IDE** (VS Code-based editor) | Two documented user settings merged into the IDE `settings.json`: `jetski.cloudCodeUrl` → gateway (catalog + executor roles flow through the same CloudCode injection as App 2.0), and `codeiumDev.languageServerEnv` → `GEMINI_API_KEY=liftgate-local` + `GOOGLE_GEMINI_BASE_URL` so the IDE language server's `gemini-api://` client reaches the gateway | `~/.config/Antigravity IDE/User/settings.json` (Linux), `%APPDATA%\Antigravity IDE\User\settings.json` (Windows), `~/Library/Application Support/Antigravity IDE/User/settings.json` (macOS) (`ide.rs`) |

IDE sync safety rules: every unrelated settings key is preserved (JSONC comments/trailing commas are parsed, values round-tripped); a one-time `0600` `.liftgate.bak` backup is kept; a real user-provided `GEMINI_API_KEY` or non-loopback `GOOGLE_GEMINI_BASE_URL` is never overwritten or removed; an unparseable file is left byte-identical and reported. OAuth tokens live in the IDE's state database and are never read or written. Restart the IDE once after applying so the language server picks up the new endpoint and env.

### C. Prompt Cache Behavior (what is and is not touched)

There are three distinct "cache" concepts; liftgate only manages the third:

1. **Native model prompt cache (Google/Claude/GPT via OAuth):** never touched. Native requests bypass the translator entirely (`passthrough`), so Google's server-side implicit caching and any client cache hints pass through byte-for-byte. liftgate writes no cache-disabling flags into `settings.json` or the desktop env hook.
2. **HTTP `Cache-Control: no-cache` on SSE responses:** this is an HTTP transport header on streaming responses (`text/event-stream`) so intermediaries never buffer or replay a live stream. It has no effect on LLM prompt caching.
3. **Liftgate upstream prompt cache (`cache_control: ephemeral`):** for Anthropic Messages providers, the translator injects up to 4 sliding breakpoints (system, last tool, last two user turns) so multi-turn agent loops get prefix cache hits. Controlled by `routing.promptCacheControl` (default **on**). OpenAI-compatible providers use server-side automatic prefix caching; the gateway only reads `usage.prompt_tokens_details.cached_tokens` for telemetry.

**Background guard and cache:** when a request is classified as a background utility call (title generation, `/compact` summary), it is routed to `BackgroundModel` at `minimal` effort and translated with `skip_cache: true` — no `cache_control` breakpoints are emitted for that one request. Rationale: utility prompts are one-shot and share no prefix with the main conversation; writing an ephemeral cache entry for them would cost a cache-write premium (Anthropic charges ~1.25× for cache creation) with zero chance of a later hit, and would occupy one of the 4 breakpoint slots. This never applies to interactive turns: the guard requires no tools/media, ≤4000 approx input tokens, and an explicit utility hint (or the `flash_lite` tier). The main conversation's cache breakpoints are unaffected.

---

## 2. Antigravity Plugin & Liftgate Studio (`plugin/`)

The bundled Antigravity plugin gives you an all-in-one **Liftgate Studio** control plane directly inside Antigravity IDE alongside agent observability tools:
- **Liftgate Studio Sidecar (`plugin/sidecars/liftgate_studio/`)**: host-themed 3-tab UI tailored for the Antigravity side pane (`Models`, `Connect`, `More` → `Usage` / `Activity` / `Routing` / `Integration`) — configure any custom provider and API dialect (`anthropic-messages`, `openai-compatible`, `openai-responses`, or ChatGPT OAuth), toggle models with immediate sync, manage custom headers & thinking parameters behind progressive disclosure, tune guardrails, sync `settings.json`, and monitor live telemetry without opening an external browser.
- **MCP Server (`plugin/mcp_config.json`)**: exposes read-only tools `liftgate_status`, `liftgate_stats`, and `liftgate_routes` for agents.
- **No lifecycle hooks**: plugin versions ≤ 1.0.0 shipped a `SessionStart` status-banner hook, but the Antigravity IDE language server (2.5.x) panics (`type mismatch: cannot convert string to message` in its proto scrubber) when a hook returns an `injectSteps` payload — killing the chat session ("Failed to fetch"). The plugin no longer registers any hooks; `install-plugin` removes stale `hooks.json` from older installs, and `liftgate hook session-start` is a `{}` no-op for backward compatibility. Status lives in the Studio UI and MCP tools.

---

## 3. Security Model

| Layer | Control | Implementation |
|---|---|---|
| Network Bind | Loopback-only (`127.0.0.1`, `localhost`, `::1`); `0.0.0.0` rejected on both save and load | `config/validate.rs`, `config/mod.rs` |
| Admin API (`/api/v1/*`) | Loopback `Host` validation (DNS rebinding defense), `Sec-Fetch-Site: cross-site` block, `Origin` allowlist, JSON `Content-Type` check on mutations, `POST` required on state-changing routes | `server/api.rs`, `server/mod.rs` |
| Outbound SSRF | Remote URLs require `https://`; cloud metadata / link-local hosts blocked; the redirect policy re-validates every hop, blocks pivots to loopback/private IPs, and refuses cross-host redirects for credentialed requests | `config/validate.rs`, `server/mod.rs` |
| Secret Hygiene | `SecretString` masks API keys; provider serialization masks all custom headers; `0600` vault in `0700` dir with atomic writes and symlink rejection | `config/secret.rs`, `config/types.rs`, `config/mod.rs` |
| Telemetry Privacy | Prompts are never persisted; `sanitize_telemetry_error` redacts/strips upstream HTTP 4xx/5xx body echoes before saving `metrics.json` | `server/proxy.rs`, `telemetry.rs` |

---

## 4. Lessons Learned & Protocol Invariants

Hard-won invariants from production debugging in Antigravity Orchestrator/Executor and mixed native + Liftgate sessions. Do not regress these when touching `protocol/` or `server/`:

### 1. Never emit Liftgate-synthetic `thoughtSignature` blobs on the Gemini wire
- **Incident:** Embedding provider replay data (`agy-openai-reasoning-v1:`, `agy-anthropic-sig-v1:`, `agy-raw-sig-v1:`) inside Gemini `Part.thoughtSignature` worked while staying on the same Liftgate model, but poisoned the conversation transcript as soon as Antigravity switched back to a native Gemini model (e.g., Plan → Execution → Plan review in **Orchestrator (Neon) + GPT-6-Luna Executor** mode, or manual model switch). Google (`generativelanguage.googleapis.com` / Cloud Code) rejects any foreign opaque signature with `HTTP 400 INVALID_THOUGHT_SIGNATURE ("Corrupted thought signature.")`.
- **Invariant:**
  - Every `thoughtSignature` emitted on the Gemini wire MUST be valid standard base64 (Antigravity's Go protobuf client unmarshals `Part.thoughtSignature` into `[]byte` and fails with `illegal base64 data` on raw strings like `"skip_thought_signature_validator"`). Use `protocol::PLACEHOLDER_THOUGHT_SIGNATURE` (`"c2tpcF90aG91Z2h0X3NpZ25hdHVyZV92YWxpZGF0b3I="`).
  - Never smuggle provider-specific replay blobs through `Part.thoughtSignature` on outgoing Gemini responses. Store replay data server-side in the bounded, TTL-expiring, thread-safe in-memory `ReplayCache` (`protocol/replay_cache.rs`; zero disk persistence).
  - For OpenAI Responses (`protocol/responses.rs`), cache replay prefixes only for official OpenAI endpoints when the prefix is non-empty and every `reasoning` item carries non-empty `encrypted_content` (`can_replay_responses_prefix`).
  - Keep `sanitize_request_body` (`server/cloudcode.rs`) as defense-in-depth for legacy transcripts that still carry old Liftgate-synthetic markers: match ONLY `protocol::is_liftgate_synthetic_thought_signature(sig)` (replace with `PLACEHOLDER_THOUGHT_SIGNATURE` on `functionCall`/`function_call`, delete on thinking/other parts), fail open on parse/gzip errors, and never mutate genuine native Google signatures. Note that this passthrough sanitizer only sees native Gemini traffic when the Desktop Hook (`CLOUD_CODE_URL`) or IDE `jetski.cloudCodeUrl` routes native requests through `liftgate`, so keeping emitted wire signatures clean at the source is the primary guarantee.

### 2. Avoid identical consecutive tool-call polling loops against strict upstreams
- **Incident:** Anthropic-compatible upstreams such as Qwen reject repeated consecutive rounds containing the exact same tool call name and arguments with `HTTP 400: Repetitive tool calls detected in the conversation history`.
- **Invariant:** When building agent workflows or diagnostics on top of `liftgate`, avoid polling with identical commands in tight loops; consolidate checks or wait reactively for completion notifications.

### 3. Report real sync disk changes (`settingsChanged`) instead of guessing restart requirements
- **Lesson:** Telling users to restart Antigravity on every config save or showing a permanent green "Ready" banner creates friction and fatigue. `apply_sync` (`antigravity/mod.rs`) compares bytes before writing CLI/IDE settings and desktop hook files so `SyncStatus.settings_changed` is `true` only when on-disk integration files actually changed — letting Liftgate Studio show a quiet header when healthy and surface a dismissible restart hint only when needed.
