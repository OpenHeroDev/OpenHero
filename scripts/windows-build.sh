#!/usr/bin/env bash
# Cross-compiles OpenHero for Windows (x86_64-pc-windows-msvc) from Linux.
#
# The build runs in the kjk-dev container using cargo-xwin, into this
# checkout's own target-win folder so it never disturbs target-box.
#
# Usage:
#   scripts/windows-build.sh [extra cargo arguments]
#   scripts/windows-build.sh check [extra cargo arguments]
#
# Release binaries are written to:
#   target-win/x86_64-pc-windows-msvc/release/openhero.exe
#   target-win/x86_64-pc-windows-msvc/release/openhero-launcher.exe
#   target-win/x86_64-pc-windows-msvc/release/tor.exe
set -euo pipefail

cd "$(dirname "$0")/.."

if [ "${1:-}" = "check" ]; then
    shift
    cmd=(
        cargo xwin check
        --target x86_64-pc-windows-msvc
        -p openhero -p openhero-launcher -p cli
        "$@"
    )
else
    cmd=(
        cargo xwin build --release
        --target x86_64-pc-windows-msvc
        -p openhero -p openhero-launcher -p cli
        "$@"
    )
fi

if [ -f /run/.containerenv ] || [ -n "${CONTAINER_ID:-}" ]; then
    CARGO_TARGET_DIR=target-win exec "${cmd[@]}"
fi
exec distrobox enter kjk-dev -- env CARGO_TARGET_DIR=target-win "${cmd[@]}"
