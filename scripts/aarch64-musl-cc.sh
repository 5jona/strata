#!/usr/bin/env bash
set -euo pipefail

if ! command -v zig >/dev/null 2>&1; then
    echo "zig not found on PATH; run via 'mise exec -- ...' or install zig = \"0.14.1\"" >&2
    exit 1
fi

args=()
for arg in "$@"; do
    case "${arg}" in
        --target=aarch64-unknown-linux-musl)
            args+=("--target=aarch64-linux-musl")
            ;;
        *)
            args+=("${arg}")
            ;;
    esac
done

exec zig cc -target aarch64-linux-musl "${args[@]+"${args[@]}"}"

