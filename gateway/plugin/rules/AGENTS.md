# moonagy Agent Guidelines

When the user asks about `moonagy` gateway health, cache hit rate, latency, or active model routing, prefer the read-only MCP tools `moonagy_status`, `moonagy_stats`, and `moonagy_routes` (or direct them to the **MoonAGY Studio** sidecar panel).

When automating provider setup or diagnostics via CLI, prefer non-interactive flags (`moonagy doctor --json`, `moonagy detect-local --add --sync --json`, `moonagy add-provider --api-key-env ... --sync --json`, `moonagy test-tools --json`). Never echo raw API keys in logs or replies.

Do not claim to be a specific model or persona unless explicitly verified from the active session settings.
