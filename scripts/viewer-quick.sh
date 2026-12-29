#!/usr/bin/env bash
# Builds the OpenHero program quickly while a feature is being worked on.
#
# The build runs in the kjk-dev container, into this checkout's own
# target-box folder, with the release profile. The only difference from a
# normal release build is that the program's own crates (openhero, viewer and
# the viewer plugin crates) are compiled incrementally. Incremental
# compilation keeps the parts of a crate that did not change since the last
# build, so a small change rebuilds in seconds instead of about 20 to 24.
# Bevy, Ruffle and the other outside crates are compiled exactly as before, so
# a target-box copied from another checkout is reused as it is and nothing is
# compiled from scratch.
#
# The program built this way runs a little slower than a normal release
# build, because the compiler optimises across fewer of its parts. Use a
# normal `cargo build --release -p openhero` for the release folder.
#
# Switching between this script and a normal release build in the same
# target-box rebuilds the program's own crates once, and nothing else.
#
# A new plugin crate needs its own `--config` line below.
#
# Usage: scripts/viewer-quick.sh [extra cargo arguments]
# The binary is target-box/release/openhero.
set -euo pipefail

cd "$(dirname "$0")/.."

quick=(
    cargo build --release -p openhero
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

# Only one OpenHero build may run on the machine at a time, because one build
# already uses 9 of its 12 threads. A second copy of this script waits here,
# whichever checkout it was started from. It does not see a plain `cargo build`
# that was started without this script.
exec 9>"${XDG_RUNTIME_DIR:-/tmp}/openhero-build.lock"
if ! flock -n 9; then
    echo "Another OpenHero build is running. This one starts when it ends."
    flock 9
fi

# A machine can have a program that closes a running game before a build, so
# that nobody tests and compiles at the same time. Without one, nothing happens.
if command -v openhero-close-game >/dev/null; then
    openhero-close-game --what "The branch $(git branch --show-current)" 9>&-
fi

if [ -f /run/.containerenv ] || [ -n "${CONTAINER_ID:-}" ]; then
    CARGO_TARGET_DIR=target-box "${quick[@]}" 9>&-
else
    distrobox enter kjk-dev -- env CARGO_TARGET_DIR=target-box "${quick[@]}" 9>&-
fi

if [ -d target-box/release ]; then
    size_kb=$(du -sk target-box/release | awk '{print $1}')
    if [ "${size_kb:-0}" -gt 12582912 ]; then
        size_gb=$((size_kb / 1048576))
        echo "Note: target-box/release is ${size_gb} GB; run scripts/sweep-target-box.py to prune stale outputs."
    fi
fi
