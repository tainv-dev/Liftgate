#!/usr/bin/env bash
set -euo pipefail

# One-command installer for liftgate on Linux and macOS from this checkout.
# Builds the binary with cargo, installs the background service + Antigravity
# desktop hook, installs the Liftgate Studio plugin, and verifies gateway health.

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${LIFTGATE_BIN_DIR:-${HOME}/.local/bin}"
BIN_PATH="${BIN_DIR}/liftgate"

if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: Rust is required to build liftgate from source: install it from https://rustup.rs and re-run." >&2
  exit 1
fi

echo "==> Building liftgate (cargo build --release)..."
cargo build --release --locked --manifest-path "${REPO_DIR}/Cargo.toml"
mkdir -p "${BIN_DIR}"
install -m 755 "${REPO_DIR}/target/release/liftgate" "${BIN_PATH}"
echo "✓ Installed binary: ${BIN_PATH}"

echo "==> Installing background service & Antigravity integration..."
"${BIN_PATH}" install --sync

# Remove the pre-rename MoonAGY binary; `liftgate install` above removed its
# service and Antigravity entries and moved its settings.
if [[ -f "${BIN_DIR}/moonagy" ]]; then
  rm -f "${BIN_DIR}/moonagy"
  echo "✓ Removed the old MoonAGY binary: ${BIN_DIR}/moonagy"
fi

echo "==> Installing Antigravity plugin (Liftgate Studio, MCP, rules, skill)..."
"${BIN_PATH}" install-plugin --source "${REPO_DIR}/plugin"

echo "==> Running diagnostics..."
"${BIN_PATH}" doctor || true

echo ""
echo "Ready!"
echo "  1. Restart Antigravity (the desktop hook routes it through the gateway at launch only)."
echo "  2. Open the Liftgate Studio panel, add a provider (API key, OpenRouter, Bedrock, local runtime or ChatGPT sign-in) and click Save & Apply."
if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
  echo ""
  echo "Note: add ${BIN_DIR} to your PATH to run \`liftgate\` from a terminal:"
  echo "  export PATH=\"${BIN_DIR}:\$PATH\""
fi
