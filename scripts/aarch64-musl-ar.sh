#!/usr/bin/env bash
set -euo pipefail

if ! command -v zig >/dev/null 2>&1; then
    echo "zig not found on PATH; run via 'mise exec -- ...' or install zig = \"0.14.1\"" >&2
    exit 1
fi

exec zig ar "$@"

