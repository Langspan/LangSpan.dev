from concurrent.futures import FIRST_EXCEPTION, ThreadPoolExecutor, wait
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
TRUNK_RED_SECONDS = 10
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


class TrunkRed(ValueError):
    """The landing may not go: trunk is red, or GitHub couldn't say whether it is."""


class OpenTrunkRed(TrunkRed):
    """Trunk is red: a verdict no other lane can change, so the gate stops at once."""


def time_left(deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise TrunkRed(f"the trunk-red check took over {TRUNK_RED_SECONDS}s. Check the network and land again.")
    return left


def github_repo(deadline):
    """OWNER/REPO of the remote .langspan/land.json lands to (default origin)."""
    config = Path(__file__).resolve().parents[1] / ".langspan" / "land.json"
    remote = json.loads(config.read_text(encoding="utf-8")).get("remote", "origin") if config.is_file() else "origin"
    result = subprocess.run(["git", "remote", "get-url", "--", remote], capture_output=True, text=True,
                            timeout=time_left(deadline))
    url = result.stdout.strip()
    found = re.search(r"github\.com[:/]+([^/\s]+)/([^/\s]+?)(?:\.git)?/?$", url)
    if result.returncode != 0 or not found:
        raise TrunkRed(f"can't tell which GitHub repository remote {remote} ({url or 'unset'}) is, so the "
                       "trunk-red check can't run. Point it at github.com/OWNER/REPO.")
    return f"{found.group(1)}/{found.group(2)}"


def gh_executable():
    found = shutil.which("gh")
    if found:
        return found
    for path in ("/opt/homebrew/bin/gh", "/usr/local/bin/gh"):
        if os.access(path, os.X_OK):
            return path
    raise TrunkRed("gh is not installed or not on PATH, so the trunk-red check can't run. "
                   "Install GitHub CLI, run `gh auth login`, and land again.")


def open_trunk_red(repo, deadline):
    argv = [gh_executable(), "issue", "list", "-R", repo, "--state", "open", "--label", "trunk-red",
            "--limit", "20", "--json", "number,title,url,body"]
    try:
        result = subprocess.run(argv, capture_output=True, text=True, timeout=time_left(deadline))
    except subprocess.TimeoutExpired:
        raise TrunkRed(f"gh didn't list {repo}'s trunk-red issues within the check's {TRUNK_RED_SECONDS}s. "
                       "Check the network and land again.") from None
    if result.returncode != 0:
        detail = (result.stderr.strip().splitlines() or [f"exit {result.returncode}"])[-1]
        raise TrunkRed(f"gh couldn't list {repo}'s trunk-red issues ({detail}). "
                       "Run `gh auth status`, fix what it reports, and land again.")
    try:
        issues = json.loads(result.stdout)
        return [(int(i["number"]), str(i["title"]), str(i["url"]), red_commit(str(i.get("body") or "")))
                for i in issues]
    except (ValueError, TypeError, KeyError):
        raise TrunkRed(f"gh's list of {repo}'s trunk-red issues is unreadable; land again.") from None


def red_commit(body):
    """The commit a trunk-red issue holds promotion at, as check.yml and macos-postmerge.yml write it."""
    found = re.search(r"Hold promotion at `([0-9a-f]{7,40})`", body)
    return found.group(1) if found else None


def repaired(message):
    """The issue numbers MESSAGE's `Fixes-trunk-red: #N` lines name."""
    return {int(n) for n in re.findall(r"(?im)^fixes-trunk-red:\s*(?:\S*/issues/|#)(\d+)\s*$", message)}


def trunk_red_check(base):
    """Refuse the landing while REPO has an open trunk-red issue, unless it only reverts.

    See declared_repair for what a landing must be to go while an issue is
    open. The whole check, every git and gh call in it, has TRUNK_RED_SECONDS.
    """
    print(f"land-gate: trunk-red check (limit {TRUNK_RED_SECONDS}s)", flush=True)
    start = time.monotonic()
    deadline = start + TRUNK_RED_SECONDS
    try:
        repo = github_repo(deadline)
        issues = open_trunk_red(repo, deadline)
        if issues:
            declared_repair(repo, issues, base, deadline)
    except TrunkRed:
        raise
    except subprocess.TimeoutExpired:
        raise TrunkRed(f"the trunk-red check took over {TRUNK_RED_SECONDS}s. Check the network and land again.") from None
    except Exception as error:
        raise TrunkRed(f"the trunk-red check failed ({type(error).__name__}: {error}).") from None
    print(f"land-gate: trunk-red check passed in {time.monotonic() - start:.2f}s", flush=True)


REVERT = re.compile(r"^This reverts commit ([0-9a-f]{40})\.", re.M)


def git_out(deadline, *args):
    return subprocess.run(["git", *args], capture_output=True, text=True, timeout=time_left(deadline))


def is_ancestor(deadline, older, newer):
    return git_out(deadline, "merge-base", "--is-ancestor", older, newer).returncode == 0


def runs_by_commit(repo, deadline, *selector):
    """{commit: [whether each run finished with success]} for REPO's runs SELECTOR picks, newest first."""
    argv = [gh_executable(), "run", "list", "-R", repo, *selector, "--limit", "100",
            "--json", "headSha,status,conclusion"]
    what = " ".join(selector)
    try:
        result = subprocess.run(argv, capture_output=True, text=True, timeout=time_left(deadline))
    except subprocess.TimeoutExpired:
        raise TrunkRed(f"gh didn't list {repo}'s runs ({what}) within the check's {TRUNK_RED_SECONDS}s.") from None
    if result.returncode != 0:
        detail = (result.stderr.strip().splitlines() or [f"exit {result.returncode}"])[-1]
        raise TrunkRed(f"gh couldn't list {repo}'s runs ({what}: {detail}), so no revert can be checked. "
                       "Run `gh auth status`, fix what it reports, and land again.")
    runs = {}
    try:
        for run in json.loads(result.stdout):
            ok = run["status"] == "completed" and run["conclusion"] == "success"
            runs.setdefault(str(run["headSha"]), []).append(ok)
    except (ValueError, TypeError, KeyError):
        raise TrunkRed(f"gh's list of {repo}'s runs ({what}) is unreadable; land again.") from None
    return runs


def known(deadline, commit):
    return git_out(deadline, "rev-parse", "--verify", "--quiet", commit + "^{commit}").returncode == 0


def last_green(repo, deadline):
    """The newest trunk commit whose trunk workflow runs all finished with success."""
    runs = runs_by_commit(repo, deadline, "--branch", "trunk")
    green = next((sha for sha, oks in runs.items() if all(oks)), None)
    if green is None or not known(deadline, green):
        raise TrunkRed(f"no green trunk run is known here among {repo}'s last 100 trunk runs, "
                       "so no revert can be checked. Fetch trunk and land again.")
    return green


def green_before(repo, red, deadline):
    """The newest ancestor of RED green on every workflow that opens trunk-red issues.

    check.yml's trunk runs and macos-postmerge.yml's runs both open them; a commit
    counts only when it has runs of both and all of them passed.
    """
    linux = runs_by_commit(repo, deadline, "--branch", "trunk")
    macos = runs_by_commit(repo, deadline, "--workflow", "macos-postmerge.yml")
    floor = None
    for sha in linux:
        if not (all(linux[sha]) and macos.get(sha) and all(macos[sha])):
            continue
        if known(deadline, sha) and is_ancestor(deadline, sha, red) and (
                floor is None or is_ancestor(deadline, floor, sha)):
            floor = sha
    if floor is None:
        raise TrunkRed(f"no ancestor of the red commit {red[:12]} is known green on both trunk and macOS "
                       "post-merge runs, so no revert can be checked. Fetch trunk and land again.")
    return floor


def exact_revert(deadline, commit, target):
    """Whether COMMIT's tree is exactly TARGET reverted onto COMMIT's parent, with no conflict."""
    rebuilt = git_out(deadline, "merge-tree", "--write-tree", f"--merge-base={target}",
                      f"{commit}^", f"{target}^")
    tree = git_out(deadline, "rev-parse", "--verify", "--quiet", f"{commit}^{{tree}}")
    return (rebuilt.returncode == 0 and tree.returncode == 0
            and rebuilt.stdout.split("\n", 1)[0].strip() == tree.stdout.strip())


def declared_repair(repo, issues, base, deadline):
    """Let the landing through only if each commit is an exact revert of a red commit.

    Each commit names an open trunk-red issue in a `Fixes-trunk-red: #N` line and
    says `This reverts commit SHA.` for a commit on trunk. Its tree must be that
    commit reverted onto its parent with no conflict, so it changes nothing else.
    When the issue names the red commit (`Hold promotion at SHA`), the reverted
    commit is that one or an ancestor of it newer than its newest ancestor green
    on every workflow that opens trunk-red issues; otherwise it landed after
    trunk's last green run. The message alone is never enough. Merge reverts
    (`-m 1`, "reversing changes made to") and `revert.reference` messages don't
    match and are refused.
    """
    numbers = {number for number, _, _, _ in issues}
    reds = {number: red for number, _, _, red in issues if red}
    log = git_out(deadline, "log", "--no-merges", "-z", "--format=%H %s%n%B", f"{base}..HEAD", "--")
    if log.returncode != 0:
        raise TrunkRed("git couldn't list the landing's commits.")
    entries = [entry for entry in log.stdout.split("\0") if entry.strip()]
    floors, problems, accepted = {}, [], []
    for entry in entries:
        commit, _, subject = entry.split("\n", 1)[0].partition(" ")
        named = repaired(entry) & numbers
        reverted = REVERT.search(entry)
        label = f"{commit[:12]} {subject}"
        if not named:
            problems.append(f"{label}: no `Fixes-trunk-red` line for an open trunk-red issue")
            continue
        if not reverted:
            problems.append(f"{label}: isn't a git revert (no `This reverts commit SHA.` line)")
            continue
        target = reverted.group(1)
        if not known(deadline, target) or not is_ancestor(deadline, target, base):
            problems.append(f"{label}: reverts {target[:12]}, which is not on trunk")
            continue
        red = next((reds[n] for n in sorted(named) if n in reds), None)
        if red is not None:
            full = git_out(deadline, "rev-parse", "--verify", "--quiet", red + "^{commit}").stdout.strip()
            if not full or not is_ancestor(deadline, full, base):
                raise TrunkRed(f"the red commit {red} the issue names isn't on trunk here. Fetch trunk and land again.")
            if full not in floors:
                floors[full] = green_before(repo, full, deadline)
            floor, why = floors[full], f"the red commit {full[:12]}'s newest green ancestor"
            if not is_ancestor(deadline, target, full):
                problems.append(f"{label}: reverts {target[:12]}, which landed after the red commit {full[:12]}")
                continue
        else:
            if "trunk" not in floors:
                floors["trunk"] = last_green(repo, deadline)
            floor, why = floors["trunk"], "trunk's last green run"
        if is_ancestor(deadline, target, floor):
            problems.append(f"{label}: reverts {target[:12]}, which landed before {why} {floor[:12]}")
            continue
        if not exact_revert(deadline, commit, target):
            problems.append(f"{label}: is not an exact revert of {target[:12]} (it changes more, less, or "
                            "resolves a conflict)")
            continue
        accepted.append((commit, target, named))
    if problems or not entries:
        listed = "; ".join(f"#{n} {title} ({url})" for n, title, url, _ in issues)
        first = issues[0][0]
        raise OpenTrunkRed(
            f"trunk is red: {repo} has an open trunk-red issue: {listed}. Until the owner closes it, only a "
            f"revert (an exact `git revert`) of a commit that broke trunk may land, each commit with the line "
            f"`Fixes-trunk-red: #{first}`. A repair that isn't such a revert needs the owner's explicit "
            f"approval. Refused commits: {'; '.join(problems) or 'none (the landing is empty)'}")
    for commit, target, named in accepted:
        print(f"land-gate: TRUNK-RED REPAIR: {commit[:12]} reverts {target[:12]} for "
              f"{', '.join(f'#{n}' for n in sorted(named))}", flush=True)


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
    if DISCOVERY + TRUNK_RED_SECONDS > TOTAL or any(
            DISCOVERY + sum(seconds for seconds, _ in lane) > TOTAL for lane in lanes):
        raise ValueError("declared tier1 lanes exceed the landing budget")
    signal.signal(signal.SIGALRM, lambda *_: stop("tier1 timed out"))
    signal.setitimer(signal.ITIMER_REAL, TOTAL - (time.monotonic() - start))
    with ThreadPoolExecutor(max_workers=len(lanes) + 2) as workers:
        integrity = workers.submit(test_integrity_record, base)
        red = workers.submit(trunk_red_check, base)
        running = [workers.submit(run_lane, lane) for lane in lanes]
        try:
            wait([red, *running], return_when=FIRST_EXCEPTION)
            if red.done() and isinstance(red.exception(), OpenTrunkRed):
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
        main()
    except TrunkRed as error:
        sys.exit(f"land-gate: refused: {error}")
    except (ValueError, OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        sys.exit(f"land-gate: failed: {error}")
