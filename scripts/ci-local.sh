#!/usr/bin/env bash
# The CI gate, run by hand: formatting, lints, and every test but the
# viewer's. GitHub Actions has not started a job on this repository since
# the account's billing lapsed, so this stands in for it before a push.
#
# The viewer's tests need a window and the audio and input libraries, so
# they are left out here. Clippy still checks the viewer when those
# libraries are installed (pkg-config finds them) and skips it with a note
# when they are not, so the gate also works in a plain container.
set -uo pipefail

cd "$(dirname "$0")/.."

excludes=(
    --exclude viewer
    --exclude openhero
    --exclude viewer_lighting
    --exclude viewer_music
    --exclude viewer_bodies
    --exclude viewer_talk
    --exclude viewer_hud
    --exclude console
    --exclude looktool
)

failures=()

if ! cargo fmt --all --check; then
    failures+=("cargo fmt --all --check")
fi

libs=(wayland-client xkbcommon alsa libudev)
clippy=(cargo clippy --workspace --all-targets --locked -- -D warnings)
if command -v pkg-config >/dev/null && ! pkg-config --exists "${libs[@]}"; then
    echo "ci-local: no window and audio libraries; clippy skips the viewer crates" >&2
    clippy=(
        cargo clippy --workspace "${excludes[@]}" --all-targets --locked
        -- -D warnings
    )
fi
if ! "${clippy[@]}"; then
    failures+=("cargo clippy")
fi

if ! cargo test --workspace --locked "${excludes[@]}"; then
    failures+=("cargo test")
fi

if ((${#failures[@]} > 0)); then
    echo "ci-local: failed steps: ${failures[*]}" >&2
    exit 1
fi
