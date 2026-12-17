#!/usr/bin/env bash
set -euo pipefail

# liftgate one-liner installer (Linux / macOS).
#
#   curl -fsSL https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.sh | bash
#
# Downloads the latest release binary (no Rust toolchain needed), installs the
# background service + Antigravity integration (App 2.0, IDE, CLI), and the
# Liftgate Studio plugin (embedded in the binary). Falls back to a source build
# only when no release binary matches this platform and cargo is available.
#
# Env overrides:
#   LIFTGATE_VERSION         pin a release tag (default: latest)
#   LIFTGATE_BIN_DIR         install dir (default: ~/.local/bin)
#   LIFTGATE_SKIP_CHECKSUM=1 skip SHA-256 verification (NOT recommended)

REPO="tainguyenwork9/Liftgate"
BIN_DIR="${LIFTGATE_BIN_DIR:-${HOME}/.local/bin}"
BIN_PATH="${BIN_DIR}/liftgate"

say() { printf '%s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

command -v curl >/dev/null 2>&1 || die "curl is required."

OS="$(uname -s)"
ARCH="$(uname -m)"
case "${OS}" in
  Linux)  OS=linux ;;
  Darwin) OS=darwin ;;
  *) die "Unsupported OS: ${OS}. On Windows use install.ps1 from the repo." ;;
esac
case "${ARCH}" in
  x86_64|amd64) ARCH=amd64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) die "Unsupported architecture: ${ARCH}" ;;
esac

if [[ -n "${LIFTGATE_VERSION:-}" ]]; then
  TAG="${LIFTGATE_VERSION}"
  BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
else
  TAG="latest"
  BASE_URL="https://github.com/${REPO}/releases/latest/download"
fi
ASSET="liftgate-${OS}-${ARCH}"

say "==> Installing liftgate (${TAG}, ${OS}/${ARCH})..."
mkdir -p "${BIN_DIR}"
TMP_FILE="$(mktemp)"
trap 'rm -f "${TMP_FILE}"' EXIT

if curl -fsSL --retry 2 -o "${TMP_FILE}" "${BASE_URL}/${ASSET}"; then
  # Verify SHA-256 checksum. Fail closed: a missing/unreadable SHA256SUMS.txt
  # or a missing entry for this asset aborts the install, unless the user
  # explicitly opts out with LIFTGATE_SKIP_CHECKSUM=1.
  if [[ "${LIFTGATE_SKIP_CHECKSUM:-}" == "1" ]]; then
    say "WARNING: LIFTGATE_SKIP_CHECKSUM=1 — skipping SHA-256 verification."
    say "WARNING: the downloaded binary will be installed WITHOUT integrity checks."
  else
    SUMS="$(curl -fsSL "${BASE_URL}/SHA256SUMS.txt")" \
      || die "Could not download ${BASE_URL}/SHA256SUMS.txt — refusing to install an unverified binary. Set LIFTGATE_SKIP_CHECKSUM=1 to skip verification (not recommended)."
    EXPECTED="$(printf '%s\n' "${SUMS}" | awk -v a="${ASSET}" '$2 == a || $2 == "*"a {print $1; exit}')"
    [[ -n "${EXPECTED}" ]] \
      || die "No checksum entry for ${ASSET} in SHA256SUMS.txt — refusing to install an unverified binary. Set LIFTGATE_SKIP_CHECKSUM=1 to skip verification (not recommended)."
    ACTUAL="$(sha256sum "${TMP_FILE}" 2>/dev/null | awk '{print $1}')"
    [[ -z "${ACTUAL}" ]] && ACTUAL="$(shasum -a 256 "${TMP_FILE}" | awk '{print $1}')"
    [[ "${ACTUAL}" == "${EXPECTED}" ]] || die "Checksum mismatch for ${ASSET} — aborting."
    say "✓ Checksum verified"
  fi
  install -m 755 "${TMP_FILE}" "${BIN_PATH}"
  say "✓ Downloaded release binary: ${BIN_PATH}"
else
  say "No prebuilt binary for ${OS}/${ARCH} — trying a source build..."
  command -v cargo >/dev/null 2>&1 || die "No release binary and Rust is not installed. Install it from https://rustup.rs and re-run."
  command -v git >/dev/null 2>&1 || die "git is required for the source fallback."
  SRC_DIR="$(mktemp -d)"
  trap 'rm -rf "${SRC_DIR}" "${TMP_FILE}"' EXIT
  if [[ "${TAG}" != "latest" ]]; then
    # Honor the pinned version in the source fallback too, not main HEAD.
    git clone --depth 1 --branch "${TAG}" "https://github.com/${REPO}.git" "${SRC_DIR}"
  else
    git clone --depth 1 "https://github.com/${REPO}.git" "${SRC_DIR}"
  fi
  cargo build --release --locked --manifest-path "${SRC_DIR}/gateway/Cargo.toml"
  install -m 755 "${SRC_DIR}/gateway/target/release/liftgate" "${BIN_PATH}"
  say "✓ Built from source: ${BIN_PATH}"
fi

say "==> Installing background service & Antigravity integration (App 2.0 / IDE / CLI)..."
"${BIN_PATH}" install --sync

# Remove the pre-rename MoonAGY binary; `liftgate install` above removed its
# service and Antigravity entries and moved its settings.
if [[ -f "${BIN_DIR}/moonagy" ]]; then
  rm -f "${BIN_DIR}/moonagy"
  echo "✓ Removed the old MoonAGY binary: ${BIN_DIR}/moonagy"
fi

say "==> Installing Liftgate Studio plugin..."
"${BIN_PATH}" install-plugin

say "==> Running diagnostics..."
"${BIN_PATH}" doctor || true

say ""
say "Ready!"
say "  1. Open Antigravity (App 2.0 or IDE) -> Liftgate Studio sidecar"
say "  2. Pick a provider preset, click Detect Local (Ollama/LM Studio), or Sign in with ChatGPT."
say "  3. Save & Apply and restart Antigravity once — your models appear in the picker, Orchestrator, and Executor."
if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
  say ""
  say "Note: add ${BIN_DIR} to PATH to run \`liftgate\` from a terminal:"
  say "  export PATH=\"${BIN_DIR}:\$PATH\""
fi