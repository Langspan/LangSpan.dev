from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


TOTAL = 59
DISCOVERY = 3
TEST_INTEGRITY_SECONDS = 3.5
STEPS = (
    ("always", 2, "python3 -I -B scripts/gen-docs.py --check --root ."),
    ("always", 2, "python3 -I -B scripts/knowledge-check.py --check"),
    ("always", 2, "python3 -I -B scripts/fixed-sleeps.py tests"),
    ("workflows", 2, "actionlint -shellcheck="),
    ("rust", 9, "cargo fmt --all --check"),
    ("always", 2, "python3 -I -B scripts/model-refs.py"),
    ("always", 2, "python3 -I -B scripts/skill-size.py"),
)
SOLO_STEPS = (
    ("always", 20, "python3 -I -B scripts/ratchets.py --check ."),
    ("always", 24, "python3 -I -B scripts/content-check.py --committed ."),
)
CARGO_CHECK = (55, "cargo check --locked --all-targets")


def without_xcode_shim_paths(env):
    """The environment the caller gave, before macOS's /usr/bin/python3 shim added to it.

    When SDKROOT is unset the shim sets it and appends /usr/local/include to CPATH and
    /usr/local/lib to LIBRARY_PATH. Build scripts rerun when those change, so a cargo
    run here would rebuild what the caller's own cargo runs built, and back again.
    The shim treats an empty SDKROOT as unset. land-gate.sh sets LANGSPAN_CALLER_SDKROOT
    to `set` when the caller's SDKROOT was non-empty and `empty` when it was empty;
    without it (an older land-gate.sh) those three values are taken as the shim's.
    """
    env = dict(env)
    caller_sdkroot = env.pop("LANGSPAN_CALLER_SDKROOT", None)
    if caller_sdkroot == "set":
        return env
    env = _without_shim_values(env)
    if caller_sdkroot == "empty":
        env["SDKROOT"] = ""
    return env


def _without_shim_values(env):
    cpath, libs = env.get("CPATH", "").split(":"), env.get("LIBRARY_PATH", "").split(":")
    if "SDKROOT" not in env or cpath[-1] != "/usr/local/include" or libs[-1] != "/usr/local/lib":
        return env
    del env["SDKROOT"]
    for name, parts in (("CPATH", cpath), ("LIBRARY_PATH", libs)):
        if len(parts) > 1:
            env[name] = ":".join(parts[:-1])
        else:
            del env[name]
    return env


def resolve_base():
    base = os.environ.get("LANGSPAN_GATE_BASE")
    refs = [base] if base else subprocess.check_output([
        "git", "for-each-ref", "--sort=refname", "--format=%(refname)",
        "refs/langspan/land/origin/trunk", "refs/remotes/origin/trunk",
    ]).splitlines()
    if not refs:
        raise ValueError("fetch origin/trunk before running tier1")
    return os.fsdecode(refs[0])


def changed_paths(base=None):
    if base is None:
        base = resolve_base()
    diff = subprocess.check_output([
        "git", "diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--",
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


def contract_steps(paths):
    core_or_protocol = any(p.startswith("crates/langspan-core/src/") or p == "src/protocol.rs"
                           for p in paths)
    if core_or_protocol or "crates/langspan-core/tests/golden/error_codes.txt" in paths or any(
            p.startswith("clients/typescript/") for p in paths):
        yield 3, ["node", "--test", "clients/typescript/test/rust-source.test.ts"]

    nextest = ["cargo", "nextest", "run", "--locked", "-p"]
    wire_tests = {
        "crates/langspan-core/tests/event_vectors.rs",
        "crates/langspan-core/tests/tolerant_responses.rs",
    }
    if core_or_protocol or wire_tests.intersection(paths) or any(
            p.startswith(("fixtures/", "src/protocol/")) for p in paths):
        yield 55, nextest + ["langspan-core", "--test", "event_vectors", "--test", "tolerant_responses"]
    if {"src/skill.md", "src/skill.rs", "src/cli/skill.rs", "src/hosts/vendor.rs"}.intersection(paths):
        skill = "cli::skill" if Path("src/cli/skill.rs").is_file() else "skill"
        name = f"{skill}::tests::every_form_of_the_always_loaded_skill_is_at_most_3500_bytes"
        yield 55, nextest + ["langspan", "--lib", "-E", f"test(={name})"]


def plan(paths):
    rust = [path for path in paths if rust_input(path)]
    workflows = any(p.startswith(".github/workflows/") or p == ".github/actionlint.yaml" for p in paths)
    def selected(steps):
        for scope, seconds, cmd in steps:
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
            yield seconds, args

    seconds, cmd = CARGO_CHECK
    cargo = [(seconds, cmd.split() + package_args(rust))] if rust else []
    solo = [[step] for step in selected(SOLO_STEPS)]
    return [list(selected(STEPS)), cargo] + solo + [[step] for step in contract_steps(paths)]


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
        except FileNotFoundError:
            if args[0] == "node":
                raise ValueError("Node.js is missing from PATH. Install Node.js 22.18 or later "
                                 "to check the TypeScript mirror.") from None
            raise
        except subprocess.CalledProcessError:
            if args[0] == "node":
                print("land-gate: Update the TypeScript mirror to match the reported Rust type.", file=sys.stderr)
            if "tolerant_responses" in args:
                print("land-gate: If a request or stored event accepts unknown fields, "
                      "add #[serde(deny_unknown_fields)] to the type at the reported path.", file=sys.stderr)
            raise
        except subprocess.TimeoutExpired:
            stop(f"{step} timed out after {seconds}s")
        print(f"land-gate: {step} passed in {time.monotonic() - start:.2f}s", flush=True)


def test_integrity_record(base):
    script = Path(__file__).with_name("test-integrity.py")
    if not script.is_file():
        return None
    try:
        with tempfile.TemporaryDirectory(prefix="ls-tier1-integrity-") as tmpdir:
            out_path = Path(tmpdir) / "findings.json"
            result = subprocess.run(
                [sys.executable, "-I", "-B", str(script), "diff", "--base", base, "--engine", "both",
                 "--deadline", str(TEST_INTEGRITY_SECONDS - 0.5), "--json", str(out_path)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
                timeout=TEST_INTEGRITY_SECONDS,
                check=False,
            )
            if result.returncode in (0, 1) and out_path.is_file():
                data = json.loads(out_path.read_text(encoding="utf-8"))
                record = {
                    "event": "test-integrity",
                    "base": data["base"],
                    "head": data["head"],
                    "findings": data["findings"],
                }
                keys = ("engine", "parse_verdict", "text_verdict", "disagreements", "renamed_tests", "engine_warning")
                record.update({key: data[key] for key in keys if key in data})
            else:
                detail = (result.stderr or "").strip().splitlines()
                record = {
                    "event": "test-integrity",
                    "base": base,
                    "error": detail[0] if detail else f"exit {result.returncode}",
                }
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        record = {"event": "test-integrity", "base": base, "error": str(error)}
    return json.dumps(record, separators=(",", ":"))


def main():
    if os.getpgrp() != os.getpid():
        os.setpgid(0, 0)
    if sys.platform == "darwin":
        caller = without_xcode_shim_paths(os.environ)
        os.environ.clear()
        os.environ.update(caller)
    start = time.monotonic()
    signal.signal(signal.SIGALRM, lambda *_: stop("path selection timed out"))
    signal.alarm(DISCOVERY)
    base = resolve_base()
    lanes = plan(changed_paths(base))
    if any(DISCOVERY + sum(seconds for seconds, _ in lane) > TOTAL for lane in lanes):
        raise ValueError("declared tier1 lanes exceed the landing budget")
    signal.signal(signal.SIGALRM, lambda *_: stop("tier1 timed out"))
    signal.setitimer(signal.ITIMER_REAL, TOTAL - (time.monotonic() - start))
    with ThreadPoolExecutor(max_workers=len(lanes) + 1) as workers:
        integrity = workers.submit(test_integrity_record, base)
        try:
            list(workers.map(run_lane, lanes))
        finally:
            record = integrity.result()
            if record is not None:
                print(record, flush=True)
    print("land-gate: passed", flush=True)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"land-gate: failed: {error}")
