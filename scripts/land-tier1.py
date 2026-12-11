from concurrent.futures import FIRST_EXCEPTION, ThreadPoolExecutor, wait
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time


TOTAL = 59
DISCOVERY = 3
TEST_INTEGRITY_SECONDS = 3.5
MAIN_RED_SECONDS = 10
MACOS_LOOKBACK = 30
STEPS = (
    ("always", 2, "python3 -I -B scripts/gen-docs.py --check --root ."),
    ("always", 2, "python3 -I -B scripts/knowledge-check.py --check"),
    ("always", 2, "python3 -I -B scripts/fixed-sleeps.py tests"),
    ("workflows", 2, "actionlint -shellcheck="),
    ("rust", 9, "cargo fmt --all --check"),
    ("always", 2, "python3 -I -B scripts/model-refs.py"),
    ("always", 2, "python3 -I -B scripts/skill-size.py"),
)
FIXTURE_STEPS_WITHOUT_GATE_CHECKS = (
    ("always", 20, "python3 -I -B scripts/ratchets.py --check ."),
    ("always", 24, "python3 -I -B scripts/content-check.py --committed ."),
)
CARGO_CHECK = (55, "cargo check --locked --all-targets")
GATE_CHECKS = Path(__file__).resolve().parents[1] / "tools" / "gate-checks"
GATE_CHECKS_BUILD = 20
GATE_CHECKS_CARGO = GATE_CHECKS_BUILD - 3
GATE_CHECKS_STALE = 3600
GATE_CHECKS_RUNS = ((5, ["ratchets", "--check", "."]),
                    (5, ["content", "--committed", "--blocklist",
                         str(Path(__file__).resolve().with_name("content-blocklist.txt")), "."]))
GATE_CHECKS_DROPPED_ENV = ("RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                           "CARGO_TARGET_DIR", "RUSTUP_TOOLCHAIN", "CARGO_INCREMENTAL")


def gate_checks_key(tool=GATE_CHECKS):
    digest = hashlib.sha256()
    inputs = [tool / "Cargo.toml", tool / "Cargo.lock", tool.parents[1] / "rust-toolchain.toml"]
    inputs += sorted((tool / "src").rglob("*.rs"))
    for path in inputs:
        data = path.read_bytes() if path.is_file() else b""
        digest.update(f"{path.relative_to(tool.parents[1])}\0{len(data)}\0".encode())
        digest.update(data)
    return digest.hexdigest()[:20]


def gate_checks_build_env(env):
    return {name: value for name, value in without_xcode_shim_paths(env).items()
            if name not in GATE_CHECKS_DROPPED_ENV and not name.startswith("CARGO_PROFILE_")
            and (name == "CARGO_BUILD_JOBS" or not name.startswith("CARGO_BUILD_"))}


def gate_checks_cache():
    if os.environ.get("XDG_CACHE_HOME"):
        base = Path(os.environ["XDG_CACHE_HOME"])
    elif sys.platform == "darwin":
        base = Path.home() / "Library" / "Caches"
    else:
        base = Path.home() / ".cache"
    return base / "langspan" / "gate-checks"


def gate_checks_binary(tool=GATE_CHECKS, cache=None):
    return (cache or gate_checks_cache()) / gate_checks_key(tool) / "gate-checks"


def gate_checks_expired(why):
    print(f"land-gate: building tools/gate-checks {why}; stopping the gate", file=sys.stderr, flush=True)
    os.killpg(os.getpgrp(), signal.SIGKILL)


def gate_checks_lock(lock, mode, deadline):
    import fcntl
    while True:
        try:
            fcntl.flock(lock, mode | fcntl.LOCK_NB)
            return
        except BlockingIOError:
            if time.monotonic() >= deadline:
                gate_checks_expired("waited past its deadline for the build lock")
            time.sleep(0.05)


def cargo_build(tool, target, deadline):
    cargo = subprocess.Popen(["cargo", "build", "--release", "--locked", "--manifest-path",
                              str(tool / "Cargo.toml"), "--target-dir", str(target)],
                             cwd=tool, env=gate_checks_build_env(os.environ))
    try:
        code = cargo.wait(timeout=max(0.0, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        gate_checks_expired("passed its deadline")
    except BaseException:
        gate_checks_expired("was interrupted")
    if code:
        raise subprocess.CalledProcessError(code, cargo.args)


def prune_gate_checks(cache, keep):
    for entry in cache.iterdir():
        if entry == keep or entry.name == "build.lock":
            continue
        try:
            if time.time() - entry.lstat().st_mtime < GATE_CHECKS_STALE:
                continue
        except FileNotFoundError:
            continue
        if entry.is_dir() and not entry.is_symlink():
            shutil.rmtree(entry, ignore_errors=True)
        elif entry.exists() or entry.is_symlink():
            entry.unlink()


def build_gate_checks(tool=GATE_CHECKS, cache=None, timeout=GATE_CHECKS_CARGO):
    import fcntl
    deadline = time.monotonic() + timeout
    cache = cache or gate_checks_cache()
    binary = gate_checks_binary(tool, cache)
    cache.mkdir(parents=True, exist_ok=True)
    with open(cache / "build.lock", "a") as shared:
        gate_checks_lock(shared, fcntl.LOCK_SH, deadline)
        binary.parent.mkdir(exist_ok=True)
        os.utime(binary.parent)
        if binary.is_file():
            return
    with open(binary.parent / "build.lock", "a") as own:
        gate_checks_lock(own, fcntl.LOCK_EX, deadline)
        if binary.is_file():
            return
        target = binary.parent / "target"
        cargo_build(tool, target, deadline)
        fd, temp = tempfile.mkstemp(dir=binary.parent, prefix=".gate-checks-")
        os.close(fd)
        try:
            shutil.copy2(target / "release" / "gate-checks", temp)
            os.replace(temp, binary)
        finally:
            if os.path.exists(temp):
                os.unlink(temp)
        shutil.rmtree(target, ignore_errors=True)
    with open(cache / "build.lock", "a") as shared:
        try:
            fcntl.flock(shared, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        prune_gate_checks(cache, binary.parent)


def gate_checks_lanes():
    if not (GATE_CHECKS / "Cargo.toml").is_file():
        print("land-gate: tools/gate-checks missing; using the Python checks", file=sys.stderr, flush=True)
        return None
    build = (GATE_CHECKS_BUILD, [sys.executable, "-I", "-B", str(Path(__file__).resolve()), "--build-gate-checks"])
    binary = str(gate_checks_binary())
    return [[build, (seconds, [binary, *args])] for seconds, args in GATE_CHECKS_RUNS]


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


def land_target():
    config = Path(__file__).resolve().parents[1] / ".langspan" / "land.json"
    data = json.loads(config.read_text(encoding="utf-8")) if config.is_file() else {}
    return data.get("remote", "origin"), data.get("onto", "main")


def resolve_base():
    base = os.environ.get("LANGSPAN_GATE_BASE")
    remote, onto = land_target()
    refs = [base] if base else subprocess.check_output([
        "git", "for-each-ref", "--sort=refname", "--format=%(refname)",
        f"refs/langspan/land/{remote}/{onto}", f"refs/remotes/{remote}/{onto}",
    ]).splitlines()
    if not refs:
        raise ValueError(f"fetch {remote}/{onto} before running tier1")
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
    solo = gate_checks_lanes() or [[step] for step in selected(FIXTURE_STEPS_WITHOUT_GATE_CHECKS)]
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
                [sys.executable, "-I", "-B", str(script), "diff", "--base", base,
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
                keys = ("engine", "parse_verdict", "renamed_tests", "engine_warning")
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


class MainRed(ValueError):
    """The landing may not go: main is red, or GitHub couldn't say whether it is."""


class OpenMainRed(MainRed):
    """Main is red: a verdict no other lane can change, so the gate stops at once."""


def time_left(deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise MainRed(f"the main-red check took over {MAIN_RED_SECONDS}s. Check the network and land again.")
    return left


def github_repo(deadline):
    """OWNER/REPO of the remote .langspan/land.json lands to (default origin)."""
    remote = land_target()[0]
    result = subprocess.run(["git", "remote", "get-url", "--", remote], capture_output=True, text=True,
                            timeout=time_left(deadline))
    url = result.stdout.strip()
    found = re.search(r"github\.com[:/]+([^/\s]+)/([^/\s]+?)(?:\.git)?/?$", url)
    if result.returncode != 0 or not found:
        raise MainRed(f"can't tell which GitHub repository remote {remote} ({url or 'unset'}) is, so the "
                       "main-red check can't run. Point it at github.com/OWNER/REPO.")
    return f"{found.group(1)}/{found.group(2)}"


def gh_executable():
    found = shutil.which("gh")
    if found:
        return found
    for path in ("/opt/homebrew/bin/gh", "/usr/local/bin/gh"):
        if os.access(path, os.X_OK):
            return path
    raise MainRed("gh is not installed or not on PATH, so the main-red check can't run. "
                   "Install GitHub CLI, run `gh auth login`, and land again.")


BOTS = {"app/github-actions", "github-actions", "github-actions[bot]"}
RED_REPORT = re.compile(r"^The (Linux|macOS) checks ended with \w+ on main at \[`[0-9a-f]+`\]\(\S*/commit/([0-9a-f]{40})\)",
                        re.M)


def gh_json(repo, deadline, argv, what):
    """ARGV's JSON output, or MainRed naming WHAT when gh fails, is slow or prints something else."""
    try:
        result = subprocess.run([gh_executable(), *argv], capture_output=True, text=True,
                                timeout=time_left(deadline))
    except subprocess.TimeoutExpired:
        raise MainRed(f"gh didn't list {repo}'s {what} within the check's {MAIN_RED_SECONDS}s. "
                       "Check the network and land again.") from None
    if result.returncode != 0:
        detail = (result.stderr.strip().splitlines() or [f"exit {result.returncode}"])[-1]
        raise MainRed(f"gh couldn't list {repo}'s {what} ({detail}). "
                       "Run `gh auth status`, fix what it reports, and land again.")
    try:
        return json.loads(result.stdout)
    except ValueError:
        raise MainRed(f"gh's list of {repo}'s {what} is unreadable; land again.") from None


def red_reports(issue):
    """(red commit, reporter) for each report github-actions wrote in ISSUE's body or comments.

    scripts/ci-main-red.py writes `The PLATFORM checks ended with RESULT on main
    at [SHORT](.../commit/SHA)`; text people wrote is ignored.
    """
    texts = [issue.get("body") or ""] if (issue.get("author") or {}).get("login") in BOTS else []
    texts += [c.get("body") or "" for c in issue.get("comments") or []
              if (c.get("author") or {}).get("login") in BOTS]
    reports = []
    for text in texts:
        found = RED_REPORT.search(text)
        if found:
            reports.append((found.group(2), found.group(1).lower()))
    return reports


def open_main_red(repo, deadline):
    issues = gh_json(repo, deadline, ["issue", "list", "-R", repo, "--state", "open", "--label", "main-red",
                                      "--limit", "20", "--json", "number,title,url,body,author,comments"],
                     "main-red issues")
    try:
        return [{"number": int(i["number"]), "title": str(i["title"]), "url": str(i["url"]),
                 "reds": red_reports(i)} for i in issues]
    except (TypeError, KeyError, AttributeError):
        raise MainRed(f"gh's list of {repo}'s main-red issues is unreadable; land again.") from None


def repaired(message):
    """The issue numbers MESSAGE's `Fixes-main-red: #N` lines name."""
    return {int(n) for n in re.findall(r"(?im)^fixes-(?:main|trunk)-red:\s*(?:\S*/issues/|#)(\d+)\s*$", message)}


def main_red_check(base):
    """Refuse the landing while REPO has an open main-red issue, unless it only reverts.

    See declared_repair for what a landing must be to go while an issue is
    open. The whole check, every git and gh call in it, has MAIN_RED_SECONDS.
    """
    print(f"land-gate: main-red check (limit {MAIN_RED_SECONDS}s)", flush=True)
    start = time.monotonic()
    deadline = start + MAIN_RED_SECONDS
    try:
        repo = github_repo(deadline)
        issues = open_main_red(repo, deadline)
        if issues:
            declared_repair(repo, issues, base, deadline)
    except MainRed:
        raise
    except subprocess.TimeoutExpired:
        raise MainRed(f"the main-red check took over {MAIN_RED_SECONDS}s. Check the network and land again.") from None
    except Exception as error:
        raise MainRed(f"the main-red check failed ({type(error).__name__}: {error}).") from None
    print(f"land-gate: main-red check passed in {time.monotonic() - start:.2f}s", flush=True)


REVERT = re.compile(r"^This reverts commit ([0-9a-f]{40})\.", re.M)


def git_out(deadline, *args):
    return subprocess.run(["git", *args], capture_output=True, text=True, timeout=time_left(deadline))


def is_ancestor(deadline, older, newer):
    return git_out(deadline, "merge-base", "--is-ancestor", older, newer).returncode == 0


def known(deadline, commit):
    found = git_out(deadline, "rev-parse", "--verify", "--quiet", commit + "^{commit}")
    return found.stdout.strip() if found.returncode == 0 else None


def linux_floor(repo, deadline):
    """The newest main commit whose main workflow runs all finished with success."""
    runs = gh_json(repo, deadline, ["run", "list", "-R", repo, "--branch", "main", "--limit", "100",
                                    "--json", "headSha,status,conclusion"], "main runs")
    verdicts = {}
    for run in runs:
        ok = run["status"] == "completed" and run["conclusion"] == "success"
        verdicts.setdefault(str(run["headSha"]), []).append(ok)
    green = next((sha for sha, oks in verdicts.items() if all(oks)), None)
    if green is None or not known(deadline, green):
        raise MainRed(f"no green main run is known here among {repo}'s last 100 main runs, "
                       "so no revert can be checked. Fetch main and land again.")
    return known(deadline, green)


def macos_floor(repo, deadline):
    """The main commit the newest successful macOS post-merge run tested.

    The commit a run tested, which may be older than its head, is in its
    `macos-postmerge-SHA` artifact's name. A scheduled run that
    found main's head already tested succeeds without that artifact, so up to
    MACOS_LOOKBACK successful runs are read, their artifacts fetched in parallel,
    and runs without one are skipped.
    """
    runs = gh_json(repo, deadline, ["run", "list", "-R", repo, "--workflow", "macos-postmerge.yml",
                                    "--status", "success", "--limit", str(MACOS_LOOKBACK),
                                    "--json", "databaseId,status,conclusion"], "macOS post-merge runs")
    passed = [run["databaseId"] for run in runs
              if run["status"] == "completed" and run["conclusion"] == "success"][:MACOS_LOOKBACK]
    workers = ThreadPoolExecutor(max_workers=8)
    try:
        fetches = [workers.submit(gh_json, repo, deadline, ["api", f"repos/{repo}/actions/runs/{run_id}/artifacts"],
                                  f"macOS post-merge run {run_id}'s artifacts") for run_id in passed]
        for fetch in fetches:
            for artifact in fetch.result()["artifacts"]:
                tested = re.fullmatch(r"macos-postmerge-([0-9a-f]{40})", str(artifact["name"]))
                if tested and known(deadline, tested.group(1)):
                    return tested.group(1)
    finally:
        workers.shutdown(wait=False, cancel_futures=True)
    raise MainRed(f"none of the newest {MACOS_LOOKBACK} successful macOS post-merge runs of {repo} tested a "
                   "main commit known here, so no revert of a macOS failure can be checked. Fetch main; if "
                   "that doesn't help, dispatch macos-postmerge.yml with sha=<a known-green main commit> "
                   f"(`gh workflow run macos-postmerge.yml -R {repo} -f sha=SHA`), wait for it to pass, "
                   "then land again.")


def git_version_at_least(deadline, wanted):
    found = re.search(r"(\d+)\.(\d+)", git_out(deadline, "version").stdout)
    return bool(found) and (int(found.group(1)), int(found.group(2))) >= wanted


def exact_revert(deadline, commit, target):
    """Whether COMMIT's tree is exactly TARGET reverted onto COMMIT's parent, with no conflict."""
    rebuilt = git_out(deadline, "merge-tree", "--write-tree", f"--merge-base={target}",
                      f"{commit}^", f"{target}^")
    tree = git_out(deadline, "rev-parse", "--verify", "--quiet", f"{commit}^{{tree}}")
    return (rebuilt.returncode == 0 and tree.returncode == 0
            and rebuilt.stdout.split("\n", 1)[0].strip() == tree.stdout.strip())


def declared_repair(repo, issues, base, deadline):
    """Let the landing through only if each commit is an exact revert of a commit that broke main.

    Each commit names an open main-red issue in a `Fixes-main-red: #N` line, says
    `This reverts commit X.` for a commit X on main, and holds exactly X reverted
    onto its parent. X broke main when it is at or before a red commit the bot
    reported in that issue and after the last commit green on that reporter's
    runs: main runs for a Linux report, the commit a successful macOS post-merge
    run tested for a macOS one, either for an unknown one. An issue with no bot
    report keeps the main-runs rule alone. Merge commits, merge reverts and
    `revert.reference` messages are refused. The message alone is never enough.
    """
    open_issues = {issue["number"]: issue for issue in issues}
    log = git_out(deadline, "log", "-z", "--format=%H %P%n%s%n%B", f"{base}..HEAD", "--")
    if log.returncode != 0:
        raise MainRed("git couldn't list the landing's commits.")
    entries = [entry for entry in log.stdout.split("\0") if entry.strip()]
    wanted = [entry for entry in entries if repaired(entry) & set(open_issues) and REVERT.search(entry)]
    workers = ThreadPoolExecutor(max_workers=2)
    floors = {"linux": workers.submit(linux_floor, repo, deadline),
              "macos": workers.submit(macos_floor, repo, deadline)} if wanted else {}
    new_git = git_version_at_least(deadline, (2, 40)) if wanted else True
    problems, accepted = [], []
    try:
        for entry in entries:
            head, _, rest = entry.partition("\n")
            commit, *parents = head.split()
            subject = rest.split("\n", 1)[0]
            label = f"{commit[:12]} {subject}"
            problem = repair_problem(entry, commit, parents, base, open_issues, floors, new_git, deadline)
            if isinstance(problem, str):
                problems.append(f"{label}: {problem}")
            else:
                accepted.append((commit,) + problem)
    finally:
        workers.shutdown(wait=False, cancel_futures=True)
    if problems or not entries:
        listed = "; ".join(f"#{i['number']} {i['title']} ({i['url']})" for i in issues)
        first = issues[0]["number"]
        raise OpenMainRed(
            f"main is red: {repo} has an open main-red issue: {listed}. Until it closes, only a "
            f"revert (an exact `git revert`) of a commit that broke main may land, each commit with the line "
            f"`Fixes-main-red: #{first}`. A repair that isn't such a revert needs the owner's explicit "
            f"approval. Refused commits: {'; '.join(problems) or 'none (the landing is empty)'}")
    for commit, target, named in accepted:
        print(f"land-gate: MAIN-RED REPAIR: {commit[:12]} reverts {target[:12]} for "
              f"{', '.join(f'#{n}' for n in sorted(named))}", flush=True)


def repair_problem(entry, commit, parents, base, open_issues, floors, new_git, deadline):
    """Why ENTRY's commit can't land while main is red, or (reverted commit, issues) when it can."""
    if len(parents) > 1:
        return "is a merge; a main-red repair must be plain revert commits"
    named = repaired(entry) & set(open_issues)
    if not named:
        return "no `Fixes-main-red` line for an open main-red issue"
    reverted = REVERT.search(entry)
    if not reverted:
        return "isn't a git revert (no `This reverts commit SHA.` line)"
    target = known(deadline, reverted.group(1))
    if not target or not is_ancestor(deadline, target, base):
        return f"reverts {reverted.group(1)[:12]}, which is not on main"
    reports = [report for n in sorted(named) for report in open_issues[n]["reds"]]
    if reports:
        broke = False
        for red, reporter in reports:
            full = known(deadline, red)
            if not full or not is_ancestor(deadline, full, base):
                raise MainRed(f"the red commit {red} the bot reported isn't on main here. "
                               "Fetch main and land again.")
            if not is_ancestor(deadline, target, full):
                continue
            kinds = [reporter] if reporter else ["linux", "macos"]
            if any(not is_ancestor(deadline, target, floors[kind].result()) for kind in kinds):
                broke = True
                break
        if not broke:
            if not any(is_ancestor(deadline, target, known(deadline, red)) for red, _ in reports):
                return f"reverts {target[:12]}, which isn't at or before a red commit the bot reported"
            return f"reverts {target[:12]}, which landed before the last green run of the failing checks"
    elif is_ancestor(deadline, target, floors["linux"].result()):
        return f"reverts {target[:12]}, which landed before main's last green run"
    if not new_git:
        return "git 2.40+ needed to verify a revert"
    if not exact_revert(deadline, commit, target):
        return f"is not an exact revert of {target[:12]} (it changes more, less, or resolves a conflict)"
    return target, named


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
    if DISCOVERY + MAIN_RED_SECONDS > TOTAL or any(
            DISCOVERY + sum(seconds for seconds, _ in lane) > TOTAL for lane in lanes):
        raise ValueError("declared tier1 lanes exceed the landing budget")
    signal.signal(signal.SIGALRM, lambda *_: stop("tier1 timed out"))
    signal.setitimer(signal.ITIMER_REAL, TOTAL - (time.monotonic() - start))
    with ThreadPoolExecutor(max_workers=len(lanes) + 2) as workers:
        integrity = workers.submit(test_integrity_record, base)
        red = workers.submit(main_red_check, base)
        running = [workers.submit(run_lane, lane) for lane in lanes]
        try:
            wait([red, *running], return_when=FIRST_EXCEPTION)
            if red.done() and isinstance(red.exception(), OpenMainRed):
                stop(f"refused: {red.exception()}")
            for lane in running:
                lane.result()
            red.result()
        finally:
            record = integrity.result()
            if record is not None:
                print(record, flush=True)
    print("land-gate: passed", flush=True)


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--land-target"]:
            print("/".join(land_target()))
            sys.exit(0)
        if sys.argv[1:] == ["--build-gate-checks"]:
            signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
            sys.exit(build_gate_checks())
        main()
    except MainRed as error:
        sys.exit(f"land-gate: refused: {error}")
    except (ValueError, OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        sys.exit(f"land-gate: failed: {error}")
