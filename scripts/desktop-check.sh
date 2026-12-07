#!/usr/bin/env bash
#
# Environment-aware Strata Desktop quality gate.
# Always validates frontend lint, typecheck, Vite build, and JS tests, then routes
# Rust workspace checks (`cargo fmt`, `clippy --workspace`, `cargo test --workspace`)
# to the active desktop toolchain:
#   1. Native Windows / macOS
#   2. Native Linux with webkit2gtk-4.1 dev headers
#   3. WSL paired with STRATA_WIN_DESKTOP_DIR (delegated to Windows cargo)
#   4. Explicit partial fallback when STRATA_ALLOW_PARTIAL_DESKTOP_CHECK=1

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="${ROOT_DIR}/desktop"

pnpm --dir "${DESKTOP_DIR}" check

cd "${DESKTOP_DIR}"

if [ "$(uname -s)" != "Linux" ]; then
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    exit 0
fi

if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists webkit2gtk-4.1; then
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    exit 0
fi

if grep -qiE 'microsoft|wsl' /proc/version 2>/dev/null \
    && command -v powershell.exe >/dev/null 2>&1 \
    && command -v wslpath >/dev/null 2>&1 \
    && [ -n "${STRATA_WIN_DESKTOP_DIR:-}" ]; then
    echo "[*] Running full Desktop Rust checks via Windows toolchain (STRATA_WIN_DESKTOP_DIR)..."
    exec bash "${ROOT_DIR}/scripts/sync-windows-desktop.sh" \
        --win-dir "${STRATA_WIN_DESKTOP_DIR}" \
        --build-mode check \
        --skip-pnpm-install
fi

if [ "${STRATA_ALLOW_PARTIAL_DESKTOP_CHECK:-0}" = "1" ]; then
    echo "[!] WARNING: STRATA_ALLOW_PARTIAL_DESKTOP_CHECK=1 — skipping strata-desktop (src-tauri) because pkg-config/webkit2gtk-4.1 and STRATA_WIN_DESKTOP_DIR are unavailable." >&2
    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    exit 0
fi

cat >&2 <<'EOF'
[!] Error: Cannot verify full desktop Rust workspace (strata-desktop / src-tauri) on Linux.
    Refusing to silently skip src-tauri while reporting desktop:check as passed.

    Option A (WSL targeting Windows Desktop):
      Create gitignored `mise.local.toml` at the repo root with:
        [env]
        STRATA_WIN_DESKTOP_DIR = '<path-to-windows-build-dir>'

    Option B (Native Linux Tauri build):
      sudo apt-get update && sudo apt-get install -y \
        libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
        patchelf libdbus-1-dev pkg-config

    Option C (Explicit partial check — NOT equivalent to CI):
      STRATA_ALLOW_PARTIAL_DESKTOP_CHECK=1 mise run check
EOF
exit 1
