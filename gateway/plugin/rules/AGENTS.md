# liftgate Agent Guidelines

When the user asks about `liftgate` gateway health, cache hit rate, latency, or active model routing, prefer the read-only MCP tools `liftgate_status`, `liftgate_stats`, and `liftgate_routes` (or direct them to the **Liftgate Studio** sidecar panel).

When automating provider setup or diagnostics via CLI, prefer non-interactive flags (`liftgate doctor --json`, `liftgate detect-local --add --sync --json`, `liftgate add-provider --api-key-env ... --sync --json`, `liftgate test-tools --json`). Never echo raw API keys in logs or replies.

Do not claim to be a specific model or persona unless explicitly verified from the active session settings.
