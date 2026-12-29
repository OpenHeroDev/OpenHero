#!/usr/bin/env bash
# Runs OpenHero crate tests quickly while a feature is being worked on.
#
# The test run executes in the kjk-dev container, into this checkout's own
# target-box folder, with the release profile. The script enables incremental
# compilation for the exact same workspace crates as scripts/viewer-quick.sh so
# Cargo fingerprints match and Bevy or other outside crates are never
# recompiled from scratch.
#
# Pass all crate selectors and test filters as arguments to this script. Batch
# multiple crates with repeated -p flags and narrow the run with --lib or
# --test <name>.
#
# Examples
#   scripts/test-quick.sh -p swtor_physics --lib
#   scripts/test-quick.sh -p fmt_swtor -p swtor_physics --lib
#   scripts/test-quick.sh -p viewer_fx --test fx_pipeline_traces trace_7_blaster_combat_pipeline
#
# A new plugin crate needs its own --config line below, matching
# scripts/viewer-quick.sh.
set -euo pipefail

cd "$(dirname "$0")/.."

quick=(
    cargo test --release
    --config profile.release.package.openhero.incremental=true
    --config profile.release.package.openhero_state.incremental=true
    --config profile.release.package.viewer_area.incremental=true
    --config profile.release.package.viewer_combat.incremental=true
    --config profile.release.package.viewer.incremental=true
    --config profile.release.package.viewer_lighting.incremental=true
    --config profile.release.package.viewer_music.incremental=true
    --config profile.release.package.viewer_bodies.incremental=true
    --config profile.release.package.viewer_fx.incremental=true
    --config profile.release.package.viewer_talk.incremental=true
    --config profile.release.package.viewer_hud.incremental=true
    --config profile.release.package.physics.incremental=true
    "$@"
)

# A machine can have a program that closes a running game before a build, so
# that nobody tests and compiles at the same time. Without one, nothing happens.
if command -v openhero-close-game >/dev/null; then
    openhero-close-game --what "The branch $(git branch --show-current)"
fi

if [ -f /run/.containerenv ] || [ -n "${CONTAINER_ID:-}" ]; then
    CARGO_TARGET_DIR=target-box "${quick[@]}"
else
    distrobox enter kjk-dev -- env CARGO_TARGET_DIR=target-box "${quick[@]}"
fi

if [ -d target-box/release ]; then
    size_kb=$(du -sk target-box/release | awk '{print $1}')
    if [ "${size_kb:-0}" -gt 12582912 ]; then
        size_gb=$((size_kb / 1048576))
        echo "Note: target-box/release is ${size_gb} GB; run scripts/sweep-target-box.py to prune stale outputs."
    fi
fi
