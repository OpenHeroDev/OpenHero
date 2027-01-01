#!/usr/bin/env -S python3 -I
"""Tests what a change can have broken, in one go.

The script finds the crates that changed, and every crate that uses them. It
compiles their tests once with scripts/test-quick.sh. Then it runs the test
programs side by side, as many as the processor and the free memory have room
for. Those that took the longest last time start first. When the effect crate is among them, it also runs the
effect traces, which need the SWTOR install. Only failures are printed in full.

By default the change is everything that is not committed. Without such a
change it is the last commit.

Examples
  scripts/test-changed.py                   what is not committed
  scripts/test-changed.py --since origin/main
  scripts/test-changed.py --all             before a merge or a push
  scripts/test-changed.py --list            only say what would be tested
  scripts/test-changed.py --no-build        run the programs of the last build
"""

import argparse
import fcntl
import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target-box/release/test-programs.json"
LOGS = ROOT / "target-box/test-logs"
BOX = "kjk-dev"
TRACES = "fx_pipeline_traces"
# How long each job took the last time.
TIMES = LOGS / "times.json"
# The tests of one program that run at a time. A trace is one test.
THREADS = 3
# One thread stays free for the desktop.
SLOTS = max(THREADS, (os.cpu_count() or 4) - 1)
# A job starts only when this much memory stays free beside what the jobs that
# just started will still take, in MB. The desktop closes windows when memory
# runs out.
SPARE_MB = 1800
JOB_MB = 900
JOB_GROWS_SECS = 6
# Traces with many cases. Each part does some of them, by OPENHERO_TRACE_PART.
SPLIT = {
    "trace_19_workbench_effects_and_tunings_are_drawn": 4,
    "trace_20_no_blade_stays_in_the_air": 4,
    "trace_23_workbench_blades_stay_on_their_stage": 4,
}
# They take very long to compile, and a quick build never needs to.
OUTSIDE = re.compile(r"^\s*Compiling (bevy|wgpu|naga|ruffle)\S* v[^(]*$")
IN_BOX = Path("/run/.containerenv").exists() or bool(os.environ.get("CONTAINER_ID"))


def output(*command):
    done = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if done.returncode:
        sys.exit(f"This command failed: {' '.join(command)}")
    return done.stdout


def changed_files(since):
    # -z keeps names with spaces or accents as they are.
    new = output("git", "ls-files", "-z", "--others", "--exclude-standard")
    if since is None:
        files = output("git", "diff", "-z", "--name-only", "--no-renames", "HEAD") + new
        # Notes that nobody has added yet do not hide the last commit.
        if any(needs_tests(f) for f in files.split("\0") if f):
            return "what is not committed", files
        files = output(
            "git", "diff", "-z", "--name-only", "--no-renames", "HEAD~1", "HEAD"
        )
        return "the last commit", files
    base = output("git", "merge-base", since, "HEAD").strip()
    files = output("git", "diff", "-z", "--name-only", "--no-renames", base)
    return f"everything since {since}", files + new


def needs_tests(file):
    return not (file.startswith(("docs/", "scripts/", ".")) or file.endswith(".md"))


def crates():
    """Every crate here, with its folder and the crates it uses."""
    data = output(
        "cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"
    )
    found = json.loads(data)["packages"]
    names = {p["name"] for p in found}
    return {
        p["name"]: {
            "folder": Path(p["manifest_path"]).parent.relative_to(ROOT).as_posix(),
            "uses": {d["name"] for d in p["dependencies"]} & names,
        }
        for p in found
    }


def affected(files, crates, dependents):
    hit = set()
    for file in filter(needs_tests, files):
        owner = [n for n, c in crates.items() if file.startswith(c["folder"] + "/")]
        # A file outside the crates, such as Cargo.lock or a data file, can
        # matter to any of them.
        hit |= set(owner) or set(crates)
    while dependents:
        more = {n for n, c in crates.items() if c["uses"] & hit} - hit
        if not more:
            break
        hit |= more
    return hit


def build(names, crates):
    """Compiles the tests and returns the programs, or stops the script."""
    # Without the program itself, Bevy would get other features and be
    # compiled again.
    wanted = sorted(names | {"openhero"})
    command = [ROOT / "scripts/test-quick.sh", "--no-run"]
    command += ["--message-format=json-render-diagnostics"]
    command += [part for name in wanted for part in ("-p", name)]
    LOGS.mkdir(parents=True, exist_ok=True)
    log_path = LOGS / "build.txt"
    # The same lock as scripts/viewer-quick.sh, so only one build runs.
    lock_path = Path(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "openhero-build.lock")
    with open(lock_path, "w") as lock, open(log_path, "w") as log:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("Another OpenHero build is running. This one starts when it ends.")
            fcntl.flock(lock, fcntl.LOCK_EX)
        run = subprocess.Popen(
            command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
        )
        programs = []
        warned = False
        for line in run.stdout:
            if line.startswith("{"):
                made = json.loads(line)
                if made.get("executable") and made.get("profile", {}).get("test"):
                    programs.append(program(made, crates))
                continue
            log.write(line)
            if OUTSIDE.match(line) and not warned:
                warned = True
                print(f"Warning: an outside crate is compiled again: {line.strip()}")
                print("This takes long. Press Ctrl+C to stop it.", flush=True)
    if run.wait():
        text = log_path.read_text()
        errors = re.findall(r"^error.*?(?:\n\n|\Z)", text, re.M | re.S)
        print("".join(errors) or text[-4000:])
        sys.exit(f"The tests do not compile. The whole output is in {log_path}")
    BUILT.write_text(json.dumps(programs, indent=1))
    return programs


def program(made, crates):
    """A test program, with its paths from the checkout's folder. The container
    has the checkout at another place than the desktop."""
    path = made["executable"]
    folder = "crates/" + made["manifest_path"].rsplit("/", 2)[1]
    return {
        "crate": next(n for n, c in crates.items() if c["folder"] == folder),
        "folder": folder,
        "name": made["target"]["name"],
        "path": path[path.index("target-box/") :],
    }


def run(job):
    """Runs one test program and returns how it went."""
    name, program, args, env, limit = job
    command = ["env", *env, "timeout", str(limit), str(ROOT / program["path"]), *args]
    if not IN_BOX:
        command = ["distrobox", "enter", BOX, "--", *command]
    start = time.monotonic()
    done = subprocess.run(
        command,
        cwd=ROOT / program["folder"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    took = time.monotonic() - start
    (LOGS / f"{name.replace(' ', '_')}.txt").write_text(done.stdout)
    counts = re.findall(
        r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", done.stdout, re.M
    )
    passed, failed, ignored = (sum(int(c[i]) for c in counts) for i in range(3))
    if done.returncode == 124:
        problem = f"stopped after {limit} seconds"
    elif done.returncode or failed:
        problem = f"{failed} failed" if failed else f"ended with code {done.returncode}"
    elif not counts:
        problem = "printed no test result"
    else:
        problem = None
    return name, problem, passed, ignored, took, done.stdout


def jobs(programs, names, traces):
    out = []
    for p in programs:
        if p["crate"] not in names:
            continue
        if p["name"] != TRACES:
            title = p["crate"] if p["name"] == p["crate"] else f"{p['crate']} {p['name']}"
            out.append((title, p, [f"--test-threads={THREADS}"], [], 300))
            continue
        if not traces:
            continue
        listed = run(("traces list", p, ["--list", "--ignored"], [], 60))[5]
        found = re.findall(r"^(\w+): test$", listed, re.M)
        if not found:
            sys.exit(f"The effect traces could not be listed:\n{listed}")
        for trace in found:
            args = ["--exact", trace, "--ignored", "--nocapture"]
            parts = SPLIT.get(trace, 1)
            for part in range(parts):
                env = [f"OPENHERO_TRACE_PART={part}/{parts}"] if parts > 1 else []
                title = f"{trace} {part + 1} of {parts}" if parts > 1 else trace
                out.append((title, p, args, env, 180))
    return out


def free_mb():
    text = Path("/proc/meminfo").read_text()
    return int(re.search(r"^MemAvailable:\s+(\d+)", text, re.M)[1]) // 1024


def run_all(todo, slots):
    """Runs the jobs side by side and yields how each went as it ends."""
    try:
        times = json.loads(TIMES.read_text())
    except (OSError, ValueError):
        times = {}
    # A new job can take long, so it goes before the others.
    waiting = sorted(todo, key=lambda job: -times.get(job[0], 1000))
    changed = threading.Condition()
    running, done = {}, []

    def work(job):
        try:
            result = run(job)
        except Exception as error:
            result = job[0], f"could not run: {error}", 0, 0, 0.0, ""
        with changed:
            del running[job[0]]
            done.append(result)
            changed.notify()

    def needs(job):
        return 1 if job[1]["name"] == TRACES else min(THREADS, slots)

    left = len(todo)
    while left:
        with changed:
            used = sum(cost for cost, _ in running.values())
            now = time.monotonic()
            new = sum(now - began < JOB_GROWS_SECS for _, began in running.values())
            roomy = not running or free_mb() - new * JOB_MB > SPARE_MB + JOB_MB
            # The longest that fits, so that no thread stands idle.
            fits = (job for job in waiting if used + needs(job) <= slots)
            job = next(fits, None) if roomy else None
            if job:
                waiting.remove(job)
                running[job[0]] = (needs(job), now)
                threading.Thread(target=work, args=(job,), daemon=True).start()
                continue
            if not done:
                # Memory can become free without a job ending.
                changed.wait(0.5)
            ended, done[:] = done[:], []
        for result in ended:
            left -= 1
            times[result[0]] = round(result[4], 1)
            yield result
    TIMES.write_text(json.dumps(times, indent=1, sort_keys=True))


def main():
    ask = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    what = ask.add_mutually_exclusive_group()
    what.add_argument("--since", metavar="COMMIT", help="everything since this commit")
    what.add_argument("--all", action="store_true", help="every crate")
    ask.add_argument(
        "--only-changed", action="store_true", help="leave out the crates that use them"
    )
    ask.add_argument("--no-traces", action="store_true", help="leave out the traces")
    ask.add_argument("--no-build", action="store_true", help="use the last build")
    ask.add_argument("--list", action="store_true", help="only say what would be tested")
    ask.add_argument(
        "--threads", type=int, default=SLOTS, help=f"tests at a time ({SLOTS})"
    )
    given = ask.parse_args()

    every = crates()
    if given.all:
        about, names = "every crate", set(every)
    else:
        about, files = changed_files(given.since)
        files = [f for f in files.split("\0") if f]
        names = affected(files, every, not given.only_changed)
    if not names:
        print(f"Nothing to test in {about}.")
        return 0
    print(f"Testing {about}: {', '.join(sorted(names))}")
    if given.list:
        return 0

    start = time.monotonic()
    if given.no_build:
        if not BUILT.exists():
            sys.exit("There is no earlier build. Run it once without --no-build.")
        programs = json.loads(BUILT.read_text())
        gone = [p for p in programs if not (ROOT / p["path"]).exists()]
        lacks = names - {p["crate"] for p in programs}
        if gone:
            sys.exit("Programs of the last build are gone. Run it without --no-build.")
        if lacks:
            print(f"Not in the last build, or without tests: {', '.join(sorted(lacks))}")
    else:
        print("Compiling the tests.", flush=True)
        programs = build(names, every)
        print(f"Compiled in {time.monotonic() - start:.0f} s.", flush=True)

    LOGS.mkdir(parents=True, exist_ok=True)
    start = time.monotonic()
    todo = jobs(programs, names, not given.no_traces)
    failures, slow, total, skipped = [], [], 0, 0
    for name, problem, passed, ignored, took, text in run_all(todo, max(1, given.threads)):
        total += passed
        skipped += ignored
        slow.append((took, name))
        if problem:
            failures.append(name)
            # A trace prints why it failed as it runs. Of the other tests,
            # libtest prints it after "failures:".
            at = text.find("\nfailures:\n")
            panic = text.find("\nthread '")
            if panic >= 0 and (at < 0 or panic < at):
                at = panic
            said = text[at:][:4000] if at >= 0 else text[-4000:]
            print(f"\nFAILED {name}: {problem}\n{said}", flush=True)
    longest = ", ".join(f"{n} {t:.0f} s" for t, n in sorted(slow, reverse=True)[:3])
    print(f"Ran {len(todo)} programs in {time.monotonic() - start:.0f} s. {total} passed.")
    print(f"The longest were {longest}.")
    if skipped:
        print(f"{skipped} tests are marked as ignored and were not run.")
    if failures:
        print(f"Failed: {', '.join(failures)}. The whole output is in {LOGS}")
    return 1 if failures or not todo else 0


if __name__ == "__main__":
    sys.exit(main())
