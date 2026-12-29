#!/usr/bin/env python3
"""Safely sweep stale artifacts from target-box/release without triggering rebuilds.

Runs OpenHero's active release build targets with --message-format=json to
collect every live output path and metadata hash, aborts immediately if Cargo
attempts to compile any outside crate, and removes only unreferenced deps/,
older incremental/ sessions per crate, and stale examples/. The libraries of
outside crates stay. Never runs cargo clean.

It compiles whatever is out of date, a dry run included. Run
openhero-close-game first, and make sure that no other build is running.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tomllib
from pathlib import Path

WORKSPACE_CRATES = {
    "openhero",
    "openhero_state",
    "viewer",
    "viewer_area",
    "viewer_bodies",
    "viewer_combat",
    "viewer_fx",
    "viewer_hud",
    "viewer_lighting",
    "viewer_music",
    "viewer_talk",
    "flash_hud",
    "physics",
    "sim",
    "play",
    "input",
    "store",
    "saber_parts",
    "tuning",
    "movie",
    "console",
    "looktool",
    "openhero-look",
    "swtor_combat_data",
    "swtor_physics",
    "swtor_prep",
    "swtor_story",
    "swtor_world",
    "swtor_world_facade",
    "fmt_swtor",
    "tor_vfs",
    "cli",
    "tor",
    "ruffle_core",
    "ruffle_render",
    "ruffle_render_wgpu",
    "ruffle_render_common_tess",
    "ruffle_render_tessellator",
    "ruffle_macros",
    "ruffle_video",
    "ruffle_video_software",
    "ruffle_web_common",
    "ruffle_wstr",
}

# These must match the flags in scripts/viewer-quick.sh and scripts/test-quick.sh.
# A missing flag makes the sweep delete outputs that those scripts still use.
QUICK_CONFIG_FLAGS = [
    "--config", "profile.release.package.openhero.incremental=true",
    "--config", "profile.release.package.openhero_state.incremental=true",
    "--config", "profile.release.package.viewer_area.incremental=true",
    "--config", "profile.release.package.viewer_combat.incremental=true",
    "--config", "profile.release.package.viewer.incremental=true",
    "--config", "profile.release.package.viewer_lighting.incremental=true",
    "--config", "profile.release.package.viewer_music.incremental=true",
    "--config", "profile.release.package.viewer_bodies.incremental=true",
    "--config", "profile.release.package.viewer_fx.incremental=true",
    "--config", "profile.release.package.viewer_talk.incremental=true",
    "--config", "profile.release.package.viewer_hud.incremental=true",
    "--config", "profile.release.package.physics.incremental=true",
]

# The crates whose test builds are kept.
TEST_CRATES = [
    "openhero", "viewer", "viewer_lighting", "viewer_fx", "viewer_bodies",
    "viewer_area", "viewer_combat", "swtor_world", "input", "tuning", "play",
    "flash_hud",
]


def in_container() -> bool:
    return Path("/run/.containerenv").exists() or bool(os.environ.get("CONTAINER_ID"))


def wrap_cargo_cmd(args: list[str]) -> list[str]:
    if in_container():
        return args
    return ["distrobox", "enter", "kjk-dev", "--", "env", "CARGO_TARGET_DIR=target-box", *args]


def check_cargo_lock(release_dir: Path) -> None:
    lock_file = release_dir / ".cargo-lock"
    if not lock_file.exists():
        return
    try:
        import fcntl
        with lock_file.open("r+b") as fh:
            try:
                fcntl.flock(fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(fh.fileno(), fcntl.LOCK_UN)
            except BlockingIOError:
                print(
                    f"Error: {lock_file} is locked by another Cargo process. Aborting.",
                    file=sys.stderr,
                )
                sys.exit(1)
    except OSError as exc:
        print(f"Warning: could not probe {lock_file}: {exc}", file=sys.stderr)


def load_workspace_crates(repo_root: Path) -> set[str]:
    """Return WORKSPACE_CRATES unioned with all package, lib, and bin names under crates/."""
    allowed = set(WORKSPACE_CRATES)
    crates_dir = repo_root / "crates"
    if not crates_dir.is_dir():
        return allowed
    for manifest in crates_dir.glob("*/Cargo.toml"):
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        pkg_name = data.get("package", {}).get("name")
        if pkg_name:
            allowed.add(pkg_name)
        lib_name = data.get("lib", {}).get("name")
        if lib_name:
            allowed.add(lib_name)
        for bin_entry in data.get("bin", []):
            bin_name = bin_entry.get("name")
            if bin_name:
                allowed.add(bin_name)
    return allowed


def stop_cargo(
    proc: subprocess.Popen, repo_root: Path, cargo_args: list[str]
) -> None:
    """Stop the wrapper and the Cargo it started.

    Cargo runs inside the container, so stopping the wrapper alone would leave
    it compiling. Only a Cargo in this checkout with the sweep's own arguments
    is stopped.
    """
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            args = (entry / "cmdline").read_bytes().split(b"\0")
            cwd = os.readlink(entry / "cwd").removeprefix("/run/host")
        except OSError:
            continue
        words = [os.fsdecode(arg) for arg in args if arg]
        is_cargo = bool(words) and Path(words[0]).name == "cargo"
        if is_cargo and words[1:] == cargo_args[1:] and Path(cwd) == repo_root:
            try:
                os.kill(int(entry.name), signal.SIGTERM)
            except OSError:
                pass
    proc.terminate()


def collect_active_outputs(repo_root: Path) -> tuple[set[Path], set[str]]:
    """Run active release targets with --message-format=json and collect live paths/hashes."""
    allowed_crates = load_workspace_crates(repo_root)
    commands = [
        ["cargo", "build", "--release", "-p", "openhero", *QUICK_CONFIG_FLAGS, "--message-format=json"],
        ["cargo", "build", "--release", "-p", "openhero", "--message-format=json"],
        ["cargo", "build", "--release", "-p", "cli", "--message-format=json"],
        [
            "cargo", "test", "--no-run", "--release", *QUICK_CONFIG_FLAGS,
            *(arg for crate in TEST_CRATES for arg in ("-p", crate)),
            "--message-format=json",
        ],
    ]
    live_paths: set[Path] = set()
    live_hashes: set[str] = set()
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = "target-box"

    for cargo_args in commands:
        cmd = wrap_cargo_cmd(cargo_args)
        proc = subprocess.Popen(
            cmd,
            cwd=repo_root,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        assert proc.stdout is not None
        assert proc.stderr is not None
        for line in proc.stdout:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if msg.get("reason") != "compiler-artifact":
                continue
            pkg_id = str(msg.get("package_id", ""))
            crate_name = msg.get("target", {}).get("name", "")
            # Abort if Cargo starts compiling a non-workspace crate from scratch.
            # A crate's own tests and examples have names of their own, so a
            # package from the crates folder counts as OpenHero's.
            in_crates = pkg_id.startswith("path+file://") and "/crates/" in pkg_id
            own = crate_name in allowed_crates or in_crates
            if not msg.get("fresh", True) and not own:
                stop_cargo(proc, repo_root, cargo_args)
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                print(
                    f"Error: Cargo started compiling outside crate '{crate_name}' ({pkg_id}). "
                    "Aborted immediately to protect target-box/release.",
                    file=sys.stderr,
                )
                sys.exit(2)
            for fn in msg.get("filenames", []):
                # The container sees the host's folders under /run/host.
                p = Path(fn.removeprefix("/run/host"))
                live_paths.add(p.resolve())
                stem = p.name.split("-")[1].split(".")[0] if "-" in p.name else ""
                if len(stem) == 16:
                    live_hashes.add(stem)

        stderr_text = proc.stderr.read()
        rc = proc.wait()
        if rc != 0:
            print(
                f"Error: command {' '.join(cargo_args)} failed with exit code {rc}:\n{stderr_text}",
                file=sys.stderr,
            )
            sys.exit(rc)

    return live_paths, live_hashes


def path_size(path: Path) -> int:
    if path.is_symlink() or not path.exists():
        return 0
    if path.is_file():
        return path.stat().st_size
    total = 0
    for root, _, files in os.walk(path):
        for f in files:
            fp = Path(root) / f
            if not fp.is_symlink():
                try:
                    total += fp.stat().st_size
                except FileNotFoundError:
                    pass
    return total


# The program's build and the test build of a crate each have their own
# incremental folder.
KEPT_INCREMENTAL = 2


def sweep_incremental(release_dir: Path, dry_run: bool) -> tuple[int, int]:
    """Keep only the newest incremental session directories of each crate."""
    inc_dir = release_dir / "incremental"
    if not inc_dir.is_dir():
        return 0, 0
    by_crate: dict[str, list[Path]] = {}
    for entry in inc_dir.iterdir():
        if not entry.is_dir():
            continue
        crate_prefix = entry.name.rsplit("-", 1)[0] if "-" in entry.name else entry.name
        by_crate.setdefault(crate_prefix, []).append(entry)

    removed = 0
    freed = 0
    for entries in by_crate.values():
        entries.sort(key=lambda p: p.stat().st_mtime, reverse=True)
        for stale in entries[KEPT_INCREMENTAL:]:
            size = path_size(stale)
            freed += size
            if dry_run:
                print(f"would remove {size:>12} {stale.relative_to(release_dir)}")
            removed += 1
            if not dry_run:
                shutil.rmtree(stale)
    return removed, freed


def is_outside_library(name: str, own_crates: set[str]) -> bool:
    """True for a compiled library, or its .d file, that is not OpenHero's.

    Other builds, such as looktool's, use outside crates that the commands
    above do not. Compiling those again takes far longer than OpenHero's own.
    """
    match = re.fullmatch(r"(.+)-[0-9a-f]{16}\.(rlib|rmeta|so|d)", name)
    if match is None:
        return False
    crate, kind = match.groups()
    if kind != "d":
        crate = crate.removeprefix("lib")
    own = {own_crate.replace("-", "_") for own_crate in own_crates}
    return crate not in own


def sweep_deps_and_examples(
    release_dir: Path,
    own_crates: set[str],
    live_paths: set[Path],
    live_hashes: set[str],
    dry_run: bool,
) -> tuple[int, int]:
    """Remove unreferenced deps/ files and stale examples/ entries."""
    top_inodes: set[int] = set()
    for p in release_dir.iterdir():
        if p.is_file():
            try:
                top_inodes.add(p.stat().st_ino)
            except FileNotFoundError:
                pass

    removed = 0
    freed = 0

    deps_dir = release_dir / "deps"
    if deps_dir.is_dir():
        for entry in deps_dir.iterdir():
            resolved = entry.resolve()
            if resolved in live_paths:
                continue
            if entry.is_file():
                try:
                    if entry.stat().st_ino in top_inodes:
                        continue
                except FileNotFoundError:
                    continue
            if any(h in entry.name for h in live_hashes):
                continue
            # Test programs have no library ending, but their .d files match.
            # Those few small files stay.
            if is_outside_library(entry.name, own_crates):
                continue
            size = path_size(entry)
            freed += size
            if dry_run:
                print(f"would remove {size:>12} {entry.relative_to(release_dir)}")
            removed += 1
            if not dry_run:
                if entry.is_dir():
                    shutil.rmtree(entry)
                else:
                    entry.unlink(missing_ok=True)

    examples_dir = release_dir / "examples"
    if examples_dir.is_dir():
        # An example exists twice, with and without the hash in its name. Both
        # names belong to one file on the disk.
        live_inodes = {
            path.stat().st_ino
            for path in live_paths
            if path.parent == examples_dir.resolve() and path.is_file()
        }
        for entry in examples_dir.iterdir():
            if entry.resolve() in live_paths:
                continue
            if entry.is_file() and entry.stat().st_ino in live_inodes:
                continue
            if any(h in entry.name for h in live_hashes):
                continue
            size = path_size(entry)
            freed += size
            if dry_run:
                print(f"would remove {size:>12} {entry.relative_to(release_dir)}")
            removed += 1
            if not dry_run:
                if entry.is_dir():
                    shutil.rmtree(entry)
                else:
                    entry.unlink(missing_ok=True)

    return removed, freed


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Report what would be deleted without modifying target-box/release.",
    )
    parser.add_argument(
        "--incremental-only",
        action="store_true",
        help="Sweep only older incremental/ session directories per crate.",
    )
    parser.add_argument(
        "--checkout",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="The checkout whose target-box/release is swept. The default is this one.",
    )
    args = parser.parse_args()

    repo_root = args.checkout.resolve()
    release_dir = repo_root / "target-box" / "release"
    if not release_dir.is_dir():
        print(f"Nothing to sweep: {release_dir} does not exist.")
        return

    check_cargo_lock(release_dir)

    inc_removed, inc_freed = sweep_incremental(release_dir, args.dry_run)
    deps_removed = 0
    deps_freed = 0

    if not args.incremental_only:
        live_paths, live_hashes = collect_active_outputs(repo_root)
        deps_removed, deps_freed = sweep_deps_and_examples(
            release_dir,
            load_workspace_crates(repo_root),
            live_paths,
            live_hashes,
            args.dry_run,
        )

    total_freed_gib = (inc_freed + deps_freed) / (1024**3)
    mode = "Dry run" if args.dry_run else "Swept"
    print(
        f"{mode}: removed {inc_removed} stale incremental dirs and {deps_removed} "
        f"stale deps/examples entries ({total_freed_gib:.2f} GiB)."
    )


if __name__ == "__main__":
    main()
