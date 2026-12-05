from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


TOTAL = 59
DISCOVERY = 3
STEPS = (
    ("always", 2, "python3 -I -B scripts/gen-docs.py --check --root ."),
    ("always", 2, "python3 -I -B scripts/knowledge-check.py --check"),
    ("always", 2, "python3 -I -B scripts/fixed-sleeps.py tests"),
    ("workflows", 2, "actionlint -shellcheck="),
    ("rust", 9, "cargo fmt --all --check"),
    ("always", 10, "python3 -I -B scripts/ratchets.py --check ."),
    ("always", 24, "python3 -I -B scripts/content-check.py --committed ."),
    ("always", 2, "python3 -I -B scripts/model-refs.py"),
    ("always", 2, "python3 -I -B scripts/skill-size.py"),
)
CARGO_CHECK = (55, "cargo check --locked")


def changed_paths():
    base = os.environ.get("LANGSPAN_GATE_BASE")
    refs = [base] if base else subprocess.check_output([
        "git", "for-each-ref", "--sort=refname", "--format=%(refname)",
        "refs/langspan/land/origin/trunk", "refs/remotes/origin/trunk",
    ]).splitlines()
    if not refs:
        raise ValueError("fetch origin/trunk before running tier1")
    diff = subprocess.check_output([
        "git", "diff", "--no-renames", "--name-only", "-z", refs[0], "HEAD", "--",
    ])
    return [os.fsdecode(path) for path in diff.split(b"\0") if path]


def rust_input(path):
    return not (path.startswith(("docs/", "scripts/", ".github/workflows/"))
                or path.endswith((".md", ".py", ".sh")) or path == ".github/actionlint.yaml")


def package_args(paths):
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--format-version", "1", "--no-deps", "--locked",
    ]))
    roots = {Path(p["manifest_path"]).parent.relative_to(metadata["workspace_root"]): p["name"]
             for p in metadata["packages"]}
    selected = set()
    for path in map(Path, paths):
        if str(path) in ("Cargo.toml", "Cargo.lock") or path.parts[0] in (
                ".cargo", ".config", "rust-toolchain", "rust-toolchain.toml"):
            return ["--workspace"]
        parent = next((p for p in path.parents if p in roots), None)
        if parent is None or (parent == Path(".") and path.parts[0] == "crates"):
            return ["--workspace"]
        selected.add(roots[parent])
    return [arg for name in sorted(selected) for arg in ("-p", name)]


def plan(paths):
    rust = [path for path in paths if rust_input(path)]
    workflows = any(p.startswith(".github/workflows/") or p == ".github/actionlint.yaml" for p in paths)
    static = []
    for scope, seconds, cmd in STEPS:
        if (scope == "rust" and not rust) or (scope == "workflows" and not workflows):
            continue
        args = cmd.split()
        if args[0] == "python3":
            if sys.platform == "darwin" and args[3] == "scripts/gen-docs.py":
                args[3:] = ["scripts/doc-read-set.py", "--generated-docs"]
            args[3] = str(Path(__file__).with_name(Path(args[3]).name))
        if args[0] == "actionlint":
            args += sorted(str(p) for p in Path(".github/workflows").glob("*.yml")
                           if not p.name.endswith(".lock.yml"))
        static.append((seconds, args))
    seconds, cmd = CARGO_CHECK
    cargo = [(seconds, cmd.split() + package_args(rust))] if rust else []
    return static, cargo


def stop(message):
    print(f"land-gate: {message}", file=sys.stderr, flush=True)
    os.killpg(os.getpgrp(), signal.SIGKILL)


def run_lane(steps):
    for seconds, args in steps:
        step = " ".join(args)
        utc = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        print(f"land-gate: {utc} {step} (limit {seconds}s)", flush=True)
        start = time.monotonic()
        try:
            subprocess.run(args, check=True, timeout=seconds)
        except subprocess.TimeoutExpired:
            stop(f"{step} timed out after {seconds}s")
        print(f"land-gate: {step} passed in {time.monotonic() - start:.2f}s", flush=True)


def main():
    if DISCOVERY + max(sum(s for _, s, _ in STEPS), CARGO_CHECK[0]) > TOTAL:
        raise ValueError("declared tier1 lanes exceed the landing budget")
    if os.getpgrp() != os.getpid():
        os.setpgid(0, 0)
    start = time.monotonic()
    signal.signal(signal.SIGALRM, lambda *_: stop("path selection timed out"))
    signal.alarm(DISCOVERY)
    lanes = plan(changed_paths())
    signal.signal(signal.SIGALRM, lambda *_: stop("tier1 timed out"))
    signal.setitimer(signal.ITIMER_REAL, TOTAL - (time.monotonic() - start))
    with ThreadPoolExecutor(max_workers=2) as workers:
        list(workers.map(run_lane, lanes))
    print("land-gate: passed", flush=True)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"land-gate: failed: {error}")
