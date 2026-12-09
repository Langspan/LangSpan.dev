#!/usr/bin/env python3
"""Check that a green test result is real.

  test-integrity.py counts FILE [--summaries N]
      Read the saved output of cargo nextest or cargo test. Green means a
      summary is present, at least one test ran, every test that ran passed
      (none failed or timed out), and no line reports an error such as a
      failed build. With --summaries N, the output must hold N summaries,
      one per shard or per test binary, so a missing shard is caught.
      Anything else is inconclusive or failed, never green.

  test-integrity.py diff [--base REV] [--json PATH]
      List what the change from the merge base with REV (default
      origin/main) to the working tree does to the checks: removed test
      functions, removed assertions, new ignore markers, deleted or renamed
      test files, changed golden files, and changed CI workflows or test
      selection. With --json PATH, write the structured findings to PATH as
      JSON without changing stdout or exit codes. Exit 1 when anything is
      listed, so each item gets a stated reason in the pull request. It
      reports; it judges nothing.

      Rust is read by two engines; the last line of stdout names those that
      ran. The text engine matches changed diff lines. The parse engine
      (tree-sitter) compares functions by file, module and name, then by
      name across files; ignores strings, comments, nested functions, code
      after a statement that always leaves the block (return, panic!,
      todo!, unreachable!, unimplemented!, process::exit, panic_any,
      resume_unwind, or a block, `if true` or `let` holding one), `if false` and cfgs that cannot hold; and counts a
      file only when a crate root reaches it through `mod` declarations. At
      the merge base an undeclared cfg name may hold; in the working tree it
      does not. An assertion or helper call counts as kept only under no
      condition it lacked before: a new `if`, `else`, `match` arm, loop or
      right side of `&&`/`||`, a closure not known to run, or an earlier `if c { return; }` or
      `let ... else { return }` flags it. A test that stops calling a helper
      that asserts (in any file of its crate directory) flags, unless the
      helper's assertions moved into the test under the call's conditions;
      an assertion moved into a function the test calls, or edited, flags.
      Closures run only through standard invokers no function in the
      repository could stand in for; an assertion inside a macro other than
      the assert family and a few that evaluate their input (vec!, format!,
      println!, write!, matches!, dbg!, ...) that the repository does not
      define or import itself (nor the assert macros) is under that macro,
      as is one in a listed macro's argument that is not a whole listed
      macro call, or in an assertion's message.
      A cfg newly gating a test that does not always hold flags
      (`new_cfg_gate`). A test renamed with an unchanged body is listed as
      renamed, not as a finding, unless a `::`-suffix of its full nextest
      name matches a `test(...)` filter in .config/nextest.toml or an
      entry of the landing quarantine (its full name, in its binary), at
      the base or head, or either file cannot be read
      (`renamed_into_filter`, or `renamed_into_quarantine`). If a `git
      grep` lookup fails, what it was for is flagged and `engine_warning`
      says so.

      --engine auto (default) lists the union of both, so the parse engine
      only adds findings; without its venv the text engine runs alone,
      stdout says why and --json adds `engine_warning`. --require-parse (or
      LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE=1) makes a missing venv an error
      (exit 2) and fails closed when the parse engine times out or fails: a
      `parse_engine_incomplete` finding in `findings` (not in either
      engine's verdict) and exit 1. Tier 1 must never pass it. --engine text or parse
      runs one engine (a parse engine error exits 2, with `error` in the
      JSON); both is auto plus, with --json, `engine`, `parse_verdict` and
      `text_verdict` (each engine's findings, null when it did not run),
      `disagreements` ({"type": "text_only" or "parse_only", "finding"},
      counted as multisets) and `renamed_tests`. --deadline SECONDS stops
      the parse engine in time to finish within SECONDS (default 60, for a
      CI run that starts with a cold cache; Tier 1 passes 3.0).

  test-integrity.py sample OUT [--count N] [--rev REV] [--deadline SECONDS] [--labels FILE]
      Run both engines over the last N (default 50) first-parent commits of
      REV (default origin/trunk) that touch Rust, each with the gate's parse
      deadline (default 3.0 s), and write per-commit and total counts to OUT
      as JSON: parse_verdict, text_verdict, union, text_only, parse_only and
      renamed_tests. Commits whose parse engine timed out or failed are
      counted in `parse_incomplete`, never as clean, and are left out of
      `denominator` and `parse_flag_rate`. FILE labels commits genuine,
      benign or noise (JSON {COMMIT: LABEL or {"label", "text_only"}}, or
      TSV COMMIT, LABEL[, TEXT_ONLY_LABEL]); stdout and OUT give the raw
      flag rate, the noise rate, the flagged and text-only commits still
      unlabelled, genuine text-only misses and `criterion_4` (noise under
      5% of the denominator, no genuine text-only miss, nothing unlabelled).

  test-integrity.py setup
      Create the parse engine's venv under the repository's Git common
      directory (langspan/test-integrity-venv, or $LANGSPAN_TEST_INTEGRITY_VENV)
      from the hash-pinned wheels in scripts/ratchets/test-integrity-requirements.txt.
      The diff command re-executes itself with that venv's interpreter.

  test-integrity.py fence FILE
      Print FILE wrapped in a Markdown text fence longer than any backtick
      run in FILE.

  test-integrity.py approval --head-sha SHA --author LOGIN --reviews-json FILE
      Exit 0 when FILE contains an active APPROVED review on SHA from a
      GitHub User other than LOGIN with OWNER, MEMBER or COLLABORATOR
      association; exit 1 otherwise.

  test-integrity.py merge-group-pr REF [--base REV] [--head REV]
      Print the pull request number from a GitHub merge-queue head ref
      (gh-readonly-queue/<base>/pr-<N>-<sha>) and exit 0. With --base REV,
      also verify that REV..HEAD (or REV..--head) contains one first-parent
      commit (one pull request in the merge group); exit 1 otherwise.
"""

import collections
import contextlib
import fnmatch
import functools
import hashlib
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import sys
import sysconfig
import tempfile
import time

NEXTEST = re.compile(r"Summary \[[^\]]*\]\s+(\d+) tests? run: (.*)")
CARGO = re.compile(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored")
ERROR = re.compile(r"^error(\[|:)", re.M)
TEST_PATH = re.compile(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$")
GOLDEN = re.compile(r"(^|/)tests/golden/")
SELECTION = re.compile(
    r"^(\.github/workflows/|\.config/nextest\.toml$|scripts/check\.sh$"
    r"|scripts/ci-test-times\.tsv$|scripts/ci-changes\.sh$|(.+/)?\.gitattributes$)"
)
ASSERT = re.compile(r"\b(assert(_eq|_ne|_matches)?!|prop_assert(_eq|_ne)?!|should_panic)")
TEST_ATTR = re.compile(r"#\[(test|tokio::test|rstest)\b|proptest!")
IGNORE = re.compile(r"#\[ignore|cfg_attr\(.*\bignore\b")
HEX_SHA = re.compile(r"^[0-9a-f]{40}$")
MERGE_GROUP_PR = re.compile(r"^(?:refs/heads/)?gh-readonly-queue/.+/pr-([0-9]+)-[0-9a-f]+$")
APPROVER_ASSOCIATIONS = frozenset({"OWNER", "MEMBER", "COLLABORATOR"})
C_ESCAPES = {
    "a": 0x07,
    "b": 0x08,
    "f": 0x0C,
    "n": 0x0A,
    "r": 0x0D,
    "t": 0x09,
    "v": 0x0B,
    "\\": 0x5C,
    '"': 0x22,
}


def counts(path, summaries=None):
    text = open(path, encoding="utf-8", errors="replace").read()
    run = passed = 0
    found = 0
    invalid_summary = False
    for m in NEXTEST.finditer(text):
        found += 1
        invalid_summary |= int(m.group(1)) == 0
        run += int(m.group(1))
        tally = re.match(r"(\d+) passed(?: \([^)]+\))?(?:,|$)", m.group(2))
        if tally:
            passed += int(tally.group(1))
        else:
            invalid_summary = True
    for m in CARGO.finditer(text):
        found += 1
        observed = int(m.group(2)) + int(m.group(3))
        invalid_summary |= m.group(1) != "ok" or observed == 0
        run += observed
        passed += int(m.group(2))
    if not found:
        print("test-integrity: inconclusive: no test summary in the output")
        return 1
    print(f"test-integrity: {found} summaries, {run} run, {passed} passed, {run - passed} not passed")
    if summaries is not None and found != summaries:
        print(f"test-integrity: inconclusive: expected {summaries} summaries, found {found}")
        return 1
    if invalid_summary:
        print("test-integrity: a summary failed or ran zero tests")
        return 1
    if ERROR.search(text):
        print("test-integrity: failed: the output reports an error")
        return 1
    return 0 if passed == run else 1


def git(*args):
    return subprocess.run(
        ["git", "--no-optional-locks", "-c", "core.attributesFile=/dev/null", *args],
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def unquote_git_path(token):
    if len(token) < 2 or not (token.startswith('"') and token.endswith('"')):
        return token
    body = token[1:-1]
    buf = bytearray()
    index = 0
    while index < len(body):
        ch = body[index]
        if ch != "\\":
            buf.extend(ch.encode("utf-8"))
            index += 1
            continue
        index += 1
        if index >= len(body):
            buf.append(ord("\\"))
            break
        esc = body[index]
        if esc in C_ESCAPES:
            buf.append(C_ESCAPES[esc])
            index += 1
        elif (
            index + 2 < len(body)
            and all("0" <= c <= "7" for c in body[index : index + 3])
            and int(body[index : index + 3], 8) <= 0xFF
        ):
            buf.append(int(body[index : index + 3], 8))
            index += 3
        else:
            buf.extend(esc.encode("utf-8"))
            index += 1
    return buf.decode("utf-8", errors="replace")


def _read_quoted_token(text, start):
    index = start + 1
    while index < len(text):
        ch = text[index]
        if ch == "\\":
            index += 2
            continue
        if ch == '"':
            return text[start : index + 1], index + 1
        index += 1
    return None, start


def _strip_diff_prefix(path, prefix):
    return path[len(prefix) :] if path.startswith(prefix) else path


def parse_diff_git_path(line):
    prefix = "diff --git "
    if not line.startswith(prefix):
        return None
    rest = line[len(prefix) :]
    if not rest:
        return None
    if rest.startswith('"'):
        src_tok, end = _read_quoted_token(rest, 0)
        if src_tok is None or end >= len(rest) or rest[end] != " ":
            return None
        dst_tok = rest[end + 1 :]
        src = _strip_diff_prefix(unquote_git_path(src_tok), "a/")
        dst = _strip_diff_prefix(unquote_git_path(dst_tok), "b/")
        return dst or src or None
    if rest.endswith('"'):
        marker = ' "b/'
        pos = rest.find(marker)
        if pos != -1:
            src = _strip_diff_prefix(rest[:pos], "a/")
            dst = _strip_diff_prefix(unquote_git_path(rest[pos + 1 :]), "b/")
            return dst or src or None
    if len(rest) >= 5 and len(rest) % 2 == 1:
        mid = len(rest) // 2
        if (
            rest[mid] == " "
            and rest.startswith("a/")
            and rest[mid + 1 :] == "b/" + rest[2:mid]
        ):
            return rest[2:mid]
    if rest.startswith("a/") and " b/" in rest:
        _, dst_part = rest.rsplit(" b/", 1)
        if dst_part:
            return dst_part
    return None


def parse_header_path(rest, prefix):
    if rest == "/dev/null":
        return None
    if rest.endswith("\t"):
        rest = rest[:-1]
    unquoted = unquote_git_path(rest)
    if unquoted.startswith(prefix):
        return unquoted[len(prefix) :]
    return unquoted or None


def iter_name_status(raw):
    tokens = raw.split("\0")
    index = 0
    while index < len(tokens) and tokens[index]:
        status = tokens[index]
        index += 1
        if status.startswith(("R", "C")):
            if index + 1 >= len(tokens):
                break
            yield status, [tokens[index], tokens[index + 1]]
            index += 2
        else:
            if index >= len(tokens):
                break
            yield status, [tokens[index]]
            index += 1


def parse_rust_diff(diff_text):
    current = None
    in_hunk = False
    for line in diff_text.splitlines():
        if line.startswith("diff --git "):
            in_hunk = False
            current = parse_diff_git_path(line)
            continue
        if not in_hunk:
            if line.startswith("--- "):
                parsed = parse_header_path(line[4:], "a/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("+++ "):
                parsed = parse_header_path(line[4:], "b/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("@@ "):
                in_hunk = True
            continue
        path = current or "<unknown>"
        if line.startswith("-") and TEST_ATTR.search(line):
            yield "removed_test", path, line[1:].strip()[:80]
        elif line.startswith("-") and ASSERT.search(line):
            yield "removed_assertion", path, line[1:].strip()[:80]
        elif line.startswith("+") and IGNORE.search(line):
            yield "new_ignore_marker", path, line[1:].strip()[:80]


def finding(kind, path, detail):
    if kind == "removed_test":
        return f"removed test in {path}: {detail}", kind, path, detail
    if kind == "removed_assertion":
        return f"removed assertion in {path}: {detail}", kind, path, detail
    if kind == "new_ignore_marker":
        return f"new ignore marker in {path}", kind, path, detail
    if kind == "new_cfg_gate":
        return f"new cfg gate on test in {path}: {detail}", kind, path, detail
    if kind == "renamed_into_quarantine":
        return f"renamed test in {path} is listed in the quarantine {detail}", kind, path, detail
    if kind == "renamed_into_filter":
        return f"renamed test in {path} matches a name filter in {NEXTEST_CONFIG}: {detail}", kind, path, detail
    return detail, kind, path, detail


def file_findings(since, *head):
    out = []
    name_status_raw = git(
        "diff", "--name-status", "-z", "-M", "--no-color", "--no-ext-diff", "--no-textconv", since, *head
    )
    for status, paths in iter_name_status(name_status_raw):
        path = paths[-1]
        if status.startswith("D") and TEST_PATH.search(paths[0]):
            out.append(finding("deleted_test_file", paths[0], f"deleted test file: {paths[0]}"))
        elif status.startswith("R") and TEST_PATH.search(paths[0]):
            detail = f"{paths[0]} -> {path}"
            out.append((f"renamed test file: {detail}", "renamed_test_file", paths[0], detail))
        if GOLDEN.search(path) and not status.startswith("A"):
            out.append(finding("changed_golden_file", path, f"changed golden file: {path}"))
        if SELECTION.search(path):
            out.append(finding("changed_ci_or_selection", path, f"changed CI or test selection: {path}"))
        elif SELECTION.search(paths[0]):
            out.append(finding("changed_ci_or_selection", paths[0], f"changed CI or test selection: {paths[0]}"))
    return out


def text_rust_findings(since, *head):
    rust_diff = git(
        "diff",
        "-U0",
        "--no-color",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--text",
        "--no-ext-diff",
        "--no-textconv",
        since,
        *head,
        "--",
        "*.rs",
    )
    return [finding(kind, path, snippet) for kind, path, snippet in parse_rust_diff(rust_diff)]


class EngineUnavailable(Exception):
    pass


class ParseTimeout(Exception):
    pass


PINS = {"tree-sitter": "0.27.0", "tree-sitter-rust": "0.24.2"}
WHEEL_PYTHONS = ((3, 11), (3, 15))
WHEEL_PLATFORMS = {("darwin", "arm64"), ("linux", "x86_64")}


def venv_dir():
    override = os.environ.get("LANGSPAN_TEST_INTEGRITY_VENV")
    if override:
        return os.path.abspath(override)
    common = git("rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    return os.path.join(common, "langspan", "test-integrity-venv")


def venv_python(venv):
    return os.path.join(venv, "Scripts", "python.exe") if os.name == "nt" else os.path.join(venv, "bin", "python")


def parser_problem():
    """None when the pinned parser wheels are importable here, else why not."""
    import importlib.metadata
    for dist, pin in PINS.items():
        try:
            found = importlib.metadata.version(dist)
        except importlib.metadata.PackageNotFoundError:
            return f"{dist} is not installed"
        if found != pin:
            return f"{dist} {found} is installed, but {pin} is pinned"
    return None


def reexec_into_venv(argv):
    if os.environ.get("LANGSPAN_TEST_INTEGRITY_REEXEC") or parser_problem() is None:
        return
    try:
        python = venv_python(venv_dir())
    except (OSError, subprocess.CalledProcessError):
        return
    if os.access(python, os.X_OK):
        env = {**os.environ, "LANGSPAN_TEST_INTEGRITY_REEXEC": "1"}
        try:
            os.execve(python, [python, "-I", "-B", os.path.abspath(__file__), *argv], env)
        except OSError:
            return


def setup_problem():
    (low, high), found = WHEEL_PYTHONS, tuple(sys.version_info[:2])
    machine = (sys.platform, platform.machine().lower())
    problem = None
    if sys.implementation.name != "cpython":
        problem = f"{sys.implementation.name} at {sys.executable} is not CPython"
    elif not low <= found <= high:
        problem = f"Python {found[0]}.{found[1]} at {sys.executable} is outside the pinned range"
    elif sysconfig.get_config_var("Py_GIL_DISABLED"):
        problem = f"Python {found[0]}.{found[1]} at {sys.executable} is a free-threaded build"
    elif machine not in WHEEL_PLATFORMS:
        problem = f"{machine[0]} {machine[1]} is not a pinned platform"
    elif machine[0] == "linux" and platform.libc_ver()[0] != "glibc":
        problem = "this Linux does not use glibc"
    if problem is None:
        return None
    return (
        f"{problem}; the pinned parser wheels cover CPython {low[0]}.{low[1]} to {high[0]}.{high[1]} "
        "(not free-threaded) on macOS arm64 or Linux x86_64 with glibc"
    )


def install_venv(venv, requirements):
    subprocess.run([sys.executable, "-I", "-m", "venv", venv], check=True)
    python = venv_python(venv)
    subprocess.run(
        [python, "-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-input",
         "--only-binary=:all:", "--require-hashes", "-r", requirements],
        check=True,
    )
    subprocess.run([python, "-I", "-c", "import tree_sitter, tree_sitter_rust"], check=True)


class StrandedVenv(Exception):
    def __init__(self, path):
        super().__init__(path)
        self.path = path


STALE_SETUP_SECONDS = 3600


def swap_in(staged, venv, scratch):
    if not os.path.lexists(venv):
        os.rename(staged, venv)
        return
    old = os.path.join(scratch, "old")
    os.rename(venv, old)
    try:
        os.rename(staged, venv)
    except OSError:
        try:
            os.rename(old, venv)
        except OSError as err:
            raise StrandedVenv(old) from err
        raise


def clear_stale_setups(venv):
    parent, prefix = os.path.dirname(venv), f".{os.path.basename(venv)}-setup-"
    for name in sorted(os.listdir(parent)):
        path = os.path.join(parent, name)
        try:
            stale = (name.startswith(prefix) and os.path.isdir(path) and not os.path.islink(path)
                     and time.time() - os.lstat(path).st_mtime > STALE_SETUP_SECONDS)
        except OSError:
            continue
        if not stale:
            continue
        if os.path.lexists(os.path.join(path, "old")):
            print(f"test-integrity: {path} holds a venv an earlier setup moved aside; left in place", file=sys.stderr)
        else:
            shutil.rmtree(path, ignore_errors=True)


def setup():
    requirements = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ratchets", "test-integrity-requirements.txt")
    if not os.path.isfile(requirements):
        print(f"test-integrity: missing {requirements}", file=sys.stderr)
        return 2
    problem = setup_problem()
    if problem:
        print(f"test-integrity: setup refused, venv not touched: {problem}", file=sys.stderr)
        return 2
    venv = venv_dir()
    parent = os.path.dirname(venv)
    os.makedirs(parent, exist_ok=True)
    clear_stale_setups(venv)
    scratch = tempfile.mkdtemp(prefix=f".{os.path.basename(venv)}-setup-", dir=parent)
    staged, stranded = os.path.join(scratch, "new"), False
    try:
        install_venv(staged, requirements)
        swap_in(staged, venv, scratch)
    except StrandedVenv as err:
        stranded = True
        print(f"test-integrity: setup failed and could not put the old venv back at {venv}; "
              f"it is kept at {err.path}: {err.__cause__}", file=sys.stderr)
        return 1
    except (OSError, subprocess.CalledProcessError) as err:
        print(f"test-integrity: setup failed, existing venv kept: {err}", file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(staged if stranded else scratch, ignore_errors=True)
    print(f"test-integrity: parse engine ready in {venv}")
    return 0


ASSERT_MACROS = frozenset(
    {"assert", "assert_eq", "assert_ne", "assert_matches", "prop_assert", "prop_assert_eq", "prop_assert_ne"}
)
TEST_ATTRS = frozenset({"test", "tokio::test", "rstest", "test_case"})
KNOWN_CFG = frozenset({
    "test", "unix", "windows", "debug_assertions", "miri", "loom", "fuzzing", "doc", "doctest",
    "target_os", "target_family", "target_arch", "target_env", "target_vendor", "target_endian",
    "target_pointer_width", "target_has_atomic", "panic", "feature", "coverage", "coverage_nightly",
    "kani", "proc_macro", "overflow_checks", "clippy", "docsrs",
})
CFG_TOKEN = re.compile(r'\s*(?:[A-Za-z_][A-Za-z0-9_]*|"(?:[^"\\]|\\.)*"|[(),=])')
CRATE_ROOT = re.compile(
    r"(?:src/(?:lib|main)\.rs|build\.rs|src/bin/[^/]+\.rs|src/bin/[^/]+/main\.rs"
    r"|(?:tests|benches|examples)/[^/]+\.rs|(?:tests|benches|examples)/[^/]+/main\.rs)"
)
MANIFEST_PATH = re.compile(r'^\s*path\s*=\s*"([^"]+\.rs)"', re.M)
DECLARED_CFG = re.compile(r"""['"]cfg\(\s*([A-Za-z_][A-Za-z0-9_]*)|rustc-(?:check-)?cfg=(?:cfg\()?([A-Za-z_][A-Za-z0-9_]*)""")
PATH_ARG = re.compile(r'\bpath\s*=\s*"([^"]+)"')
MOD_WORD = re.compile(rb"\bmod\b")
EAGER_MACROS = ASSERT_MACROS | frozenset({
    "vec", "format", "format_args", "print", "println", "eprint", "eprintln", "write", "writeln", "matches", "dbg",
    "panic", "todo", "unimplemented", "unreachable", "proptest",
})
DIVERGING_MACROS = frozenset({"panic", "todo", "unimplemented", "unreachable"})
EXIT_CALL = re.compile(r"(?:(?:::)?std::)?(?:process::exit|panic::(?:panic_any|resume_unwind))")
EXIT_USE = re.compile(r"\buse\s+(?:::)?std::(?:process|panic)::(?:\{([^}]*)\}|(\w+(?:\s+as\s+\w+)?)\s*;)")
EXIT_NAME = re.compile(r"\b(exit|panic_any|resume_unwind)(?:\s+as\s+(\w+))?\b")
TWO_OPERANDS = frozenset({"assert_eq", "assert_ne", "prop_assert_eq", "prop_assert_ne", "assert_matches"})
INVOKERS = frozenset({
    "for_each", "try_for_each", "fold", "try_fold", "any", "all", "find", "find_map", "position", "rposition",
    "retain", "retain_mut", "sort_by", "sort_by_key", "sort_unstable_by", "sort_unstable_by_key", "max_by",
    "max_by_key", "min_by", "min_by_key", "reduce", "partition", "unwrap_or_else", "map_or_else", "map_or",
    "or_else", "and_then", "get_or_insert_with", "or_insert_with", "or_insert_with_key", "spawn", "scope",
    "catch_unwind",
})
LAZY = frozenset({"map", "filter", "filter_map", "flat_map", "inspect", "take_while", "skip_while", "map_while",
                  "scan", "from_fn", "repeat_with", "successors"})
CONSUMERS = frozenset({
    "collect", "count", "sum", "product", "last", "nth", "for_each", "try_for_each", "fold", "try_fold", "any",
    "all", "find", "find_map", "position", "max", "min", "max_by", "min_by", "max_by_key", "min_by_key",
    "reduce", "partition", "unzip",
})
SUMMARY = ("name", "mod", "test", "method", "cfgs", "asserts", "calls", "receiver", "params")
CRATE_DIR = re.compile(r"(?:.*?/)?(?:src|tests|benches|examples)/")
TARGET_DIR = re.compile(r"(?:^|/)(src|tests|benches|examples)/")
DEAD_CONDITIONS = frozenset({"false", "!true"})
DEFAULT_DEADLINE = 60.0


def cfg_value(expr, known, strict, test=False):
    """True, False, or None when the build decides. An undeclared name is False only when strict."""
    tokens = [m.group(0).strip() for m in CFG_TOKEN.finditer(expr)]
    pos = 0

    def predicate():
        nonlocal pos
        name = tokens[pos]
        pos += 1
        if pos < len(tokens) and tokens[pos] == "(":
            pos += 1
            values = []
            while tokens[pos] != ")":
                values.append(predicate())
                if tokens[pos] == ",":
                    pos += 1
            pos += 1
            if name == "any":
                return True if True in values else (False if all(v is False for v in values) else None)
            if name == "all":
                return False if False in values else (True if all(v is True for v in values) else None)
            if name == "not" and len(values) == 1:
                return None if values[0] is None else not values[0]
            return None
        if pos < len(tokens) and tokens[pos] == "=":
            pos += 2
        elif name == "test" and test:
            return True
        return None if name in known or not strict else False

    try:
        return predicate()
    except IndexError:
        return None


class Side:
    """How one revision evaluates cfg: the base is lenient, the head strict."""

    def __init__(self, strict):
        self.strict = strict
        self.known = set(KNOWN_CFG)

    def state(self, cfgs, test=False):
        values = [cfg_value(c, self.known, self.strict, test) for c in cfgs]
        return False if False in values else (True if all(v is True for v in values) else None)


class RustModel:
    def __init__(self, cache_path):
        problem = parser_problem()
        if problem:
            raise EngineUnavailable(problem)
        try:
            import tree_sitter
            import tree_sitter_rust
        except ImportError as error:
            raise EngineUnavailable(f"cannot import the parser ({error})") from None
        self.parser = tree_sitter.Parser(tree_sitter.Language(tree_sitter_rust.language()))
        with open(os.path.abspath(__file__), "rb") as fh:
            self.version = f"{sorted(PINS.items())} {hashlib.sha256(fh.read()).hexdigest()}"
        self.cache_path = cache_path
        self.mods = {}
        self.used = set()
        self.dirty = False
        try:
            with open(cache_path, encoding="utf-8") as fh:
                data = json.load(fh)
            if data.get("version") == self.version:
                self.mods = data["mods"]
        except (OSError, ValueError, KeyError, AttributeError):
            pass

    def save(self):
        mods = self.mods
        if len(mods) > 4 * len(self.used) + 2000:
            mods = {oid: mods[oid] for oid in self.used if oid in mods}
        elif not self.dirty:
            return
        tmp = f"{self.cache_path}.{os.getpid()}.tmp"
        blocked = hasattr(signal, "pthread_sigmask")
        if blocked:
            signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGALRM})
        try:
            os.makedirs(os.path.dirname(self.cache_path), exist_ok=True)
            with open(tmp, "w", encoding="utf-8") as fh:
                json.dump({"version": self.version, "mods": mods}, fh)
            os.replace(tmp, self.cache_path)
            self.dirty = False
        except OSError:
            pass
        finally:
            if os.path.exists(tmp):
                os.remove(tmp)
            if blocked:
                signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGALRM})

    @staticmethod
    def text(node, src):
        return src[node.start_byte:node.end_byte].decode("utf-8", "replace")

    @staticmethod
    def line(node, src):
        start = src.rfind(b"\n", 0, node.start_byte) + 1
        end = src.find(b"\n", node.start_byte)
        return src[start:end if end >= 0 else len(src)].decode("utf-8", "replace").strip()[:80]

    def attr(self, item, src):
        attr = next((c for c in item.named_children if c.type == "attribute"), None)
        if attr is None or not attr.named_children:
            return "", ""
        args = attr.child_by_field_name("arguments")
        return self.text(attr.named_children[0], src), (self.text(args, src) if args else "")

    def attrs(self, node, src):
        return [(*self.attr(a, src), a) for a in self.leading_attrs(node)]

    def macro_name(self, node, src):
        mac = node.child_by_field_name("macro")
        return self.text(mac, src).rsplit("::", 1)[-1] if mac is not None else ""

    @staticmethod
    def leading_attrs(node):
        out = []
        sib = node.prev_sibling
        while sib is not None and sib.type in ("attribute_item", "line_comment", "block_comment"):
            if sib.type == "attribute_item":
                out.append(sib)
            sib = sib.prev_sibling
        return out[::-1]

    def inner_cfgs(self, container, src):
        found = []
        for c in container.named_children:
            if c.type == "inner_attribute_item":
                name, args = self.attr(c, src)
                if name == "cfg":
                    found.append(args[1:-1])
        return found

    @staticmethod
    def cfgs(attrs):
        return [args[1:-1] for name, args, _ in attrs if name == "cfg"]

    @staticmethod
    def classify(attrs):
        """(test node, ignore node, should_panic) from (path, args, node) attributes."""
        test = ignore = panic = None
        for name, args, node in attrs:
            if name == "ignore" or (name == "cfg_attr" and re.search(r"\bignore\b", args)):
                ignore = node
            elif name == "should_panic":
                panic = (re.sub(r"\s+", "", args), node)
            elif name in TEST_ATTRS or name.endswith("::test"):
                test = node
        return test, ignore, panic

    def scan(self, node, src, side, bound=()):
        """Live assertions [(text, line, guards)], calls [(name, line, guards)] and the names the body binds
        (locals, patterns, closure parameters).

        guards are the conditions an assertion or call runs under: ("if", condition), ("else", condition),
        ("match", value, pattern), a loop header, a closure nobody visibly calls, or a condition after which
        the block returned early ("unless" / "let-else"). Calls are calls of free functions and functions
        passed by name to a known invoker (`.for_each(check)`), not locals of that name.
        """
        found, calls = [], []
        invoked = {self.text(c.child_by_field_name("function"), src) for c in self.nodes(node, "call_expression")
                   if c.child_by_field_name("function").type == "identifier"}
        params, bound = set(bound), set()
        stack = [(node, ())]
        while stack:
            cur, guards = stack.pop()
            kind = cur.type
            if kind in ("line_comment", "block_comment", "char_literal", "function_item") or kind.endswith("string_literal"):
                continue
            pattern = cur.child_by_field_name("parameters" if kind == "closure_expression" else "pattern")
            if pattern is not None:
                bound.update(self.text(n, src) for n in self.nodes(pattern, "identifier"))
            if kind == "if_expression":
                cond = cur.child_by_field_name("condition")
                alt = cur.child_by_field_name("alternative")
                then = cur.child_by_field_name("consequence")
                if cond is None or then is None:
                    stack.extend((c, guards) for c in cur.children)
                    continue
                key = self.norm(cond, src)
                if re.sub(r"\s+", "", self.text(cond, src)) not in DEAD_CONDITIONS:
                    stack += [(cond, guards), (then, guards + (("if", key),))]
                if alt is not None:
                    stack.append((alt, guards + (("else", key),)))
                continue
            op = cur.child_by_field_name("operator") if kind == "binary_expression" else None
            if op is not None and op.type in ("&&", "||"):
                left, right = cur.child_by_field_name("left"), cur.child_by_field_name("right")
                stack += [(left, guards), (right, guards + ((op.type, self.norm(left, src)),))]
                continue
            if kind == "match_expression":
                value = cur.child_by_field_name("value")
                body = cur.child_by_field_name("body")
                key = self.norm(value, src) if value is not None else ""
                for arm in body.named_children if body is not None else []:
                    pattern = arm.child_by_field_name("pattern")
                    stack.append((arm, guards + (("match", key, self.norm(pattern, src) if pattern is not None else ""),)))
                if value is not None:
                    stack.append((value, guards))
                continue
            if kind in ("for_expression", "while_expression", "loop_expression"):
                body = cur.child_by_field_name("body")
                head = [c for c in cur.named_children if c != body]
                stack += [(c, guards) for c in head]
                if body is not None:
                    pattern = cur.child_by_field_name("pattern")
                    stack.append((body, guards + (("loop", self.norm(pattern, src) if pattern is not None else kind),)))
                continue
            if kind == "closure_expression":
                body = cur.child_by_field_name("body")
                if body is not None:
                    stack.append((body, guards + self.closure_guard(cur, src, invoked)))
                continue
            if kind == "block":
                off = False
                extra = ()
                for child in cur.named_children:
                    if child.type == "attribute_item":
                        name, args = self.attr(child, src)
                        off = off or (name == "cfg" and side.state([args[1:-1]]) is False)
                        continue
                    if not off:
                        stack.append((child, guards + extra))
                    off = False
                    if self.diverges(child, src):
                        break
                    extra += self.early_return(child, src)
                continue
            if kind == "call_expression":
                callee = self.free_function(cur.child_by_field_name("function"), src)
                if callee is not None:
                    calls.append((self.text(callee, src), self.line(cur, src), guards, False))
            runs = self.runs(cur.parent, src) if kind == "arguments" and cur.parent is not None else ()
            for c in cur.named_children if runs else []:
                named = self.free_function(c, src)
                if named is not None:
                    calls.append((self.text(named, src), self.line(c, src), guards + (("runs",) + runs,), named == c))
            if kind == "macro_invocation":
                name = self.macro_name(cur, src)
                tree = next((c for c in cur.children if c.type == "token_tree"), None)
                if name in ASSERT_MACROS and tree is not None:
                    found.append((name + " " + self.norm(tree, src), self.line(cur, src), guards + (("eager", name),)))
                stack.extend((c, guards + (("eager" if name in EAGER_MACROS else "macro", name),)) for c in cur.children)
                continue
            if kind == "token_tree":
                kids = cur.children
                before = cur.prev_sibling
                owner = (self.macro_name(cur.parent, src) if cur.parent is not None and cur.parent.type == "macro_invocation"
                         else self.text(before.prev_sibling, src) if before is not None and before.type == "!"
                         and before.prev_sibling is not None and before.prev_sibling.type == "identifier" else "")
                extra = self.parts(owner, kids, src)
                inner = {}
                for i in range(len(kids) - 2):
                    if kids[i].type == "identifier" and kids[i + 1].type == "!" and kids[i + 2].type == "token_tree":
                        name = self.text(kids[i], src)
                        if name in ASSERT_MACROS:
                            found.append((name + " " + self.norm(kids[i + 2], src), self.line(kids[i], src),
                                          guards + extra[i] + (("eager", name),)))
                        inner[i + 2] = guards + extra[i + 2] + (("eager" if name in EAGER_MACROS else "macro", name),)
                stack.extend((c, inner.get(i, guards + extra[i])) for i, c in enumerate(kids))
                continue
            stack.extend((c, guards) for c in cur.children)
        calls = [c[:3] for c in calls if not c[3] or c[0] not in bound | params]
        return found, calls, bound

    def parts(self, owner, kids, src):
        """The conditions each token of a listed macro's own token tree runs under. An argument (a
        comma-separated part) runs unconditionally only when it is a whole listed macro call, optionally
        borrowed (`&format!(..)`); anything else in it, which may hide a closure, `if`, `match`, `&&` or
        `return`, is under ("macro", owner). An assertion's message arguments (after its condition, or after
        both operands) run only when it fails: ("message", owner)."""
        out = [()] * len(kids)
        if owner not in EAGER_MACROS or len(kids) < 2:
            return out
        segment, start = 0, 1
        for i in range(1, len(kids)):
            if kids[i].type != "," and i != len(kids) - 1:
                continue
            part = kids[start:i]
            if owner in ASSERT_MACROS and segment >= (2 if owner in TWO_OPERANDS else 1):
                guard = ("message", owner)
            else:
                guard = None if self.whole_macro(part, src) or not part else ("macro", owner)
            for k in range(start, i):
                out[k] = (guard,) if guard else ()
            segment, start = segment + 1, i + 1
        return out

    def whole_macro(self, part, src):
        """Whether tokens are one call of a listed macro (`path::name!(..)`, optionally after `&`)."""
        kinds = [t.type for t in part]
        if kinds[:1] == ["&"]:
            part, kinds = part[1:], kinds[1:]
        while kinds[:2] == ["identifier", "::"]:
            part, kinds = part[2:], kinds[2:]
        return kinds == ["identifier", "!", "token_tree"] and self.text(part[0], src) in EAGER_MACROS

    def diverges(self, statement, src):
        """Whether a block statement always leaves the block: `return`; a `panic!`, `todo!`,
        `unimplemented!` or `unreachable!`; `std::process::exit`, `std::panic::panic_any` or
        `resume_unwind` (as written, or through a `use std::process::exit` or its `as` alias); a block
        holding such a statement; `if true` around one, or an `if` whose every branch has one; or a `let`
        whose value is one."""
        node = statement
        if node.type in ("expression_statement", "let_declaration"):
            node = (node.named_children[0] if node.named_children else None) if node.type == "expression_statement" \
                else node.child_by_field_name("value")
        if node is None:
            return False
        if node.type == "return_expression":
            return True
        if node.type == "macro_invocation":
            return self.macro_name(node, src) in DIVERGING_MACROS
        if node.type == "block":
            return any(self.diverges(c, src) for c in node.named_children)
        if node.type == "if_expression":
            then, alt = node.child_by_field_name("consequence"), node.child_by_field_name("alternative")
            cond = node.child_by_field_name("condition")
            branch = alt.named_children[0] if alt is not None and alt.named_children else None
            return then is not None and self.diverges(then, src) and (
                cond is not None and self.text(cond, src).strip() == "true" and alt is None
                or branch is not None and self.diverges(branch, src))
        callee = node.child_by_field_name("function") if node.type == "call_expression" else None
        written = re.sub(r"\s+", "", self.text(callee, src)) if callee is not None else ""
        return bool(written) and (bool(EXIT_CALL.fullmatch(written)) or written in self.exits(src))

    @staticmethod
    @functools.lru_cache(maxsize=16)
    def exits(src):
        """Names a file imports for std::process::exit, std::panic::panic_any and resume_unwind."""
        found = set()
        for group, single in EXIT_USE.findall(src.decode("utf-8", "replace")):
            for name, alias in EXIT_NAME.findall(group or single):
                found.add(alias or name)
        return frozenset(found)

    def param_name(self, param, src):
        """A parameter's name when its pattern is a plain identifier, else None."""
        pattern = param.child_by_field_name("pattern")
        if pattern is not None and pattern.type == "mut_pattern" and pattern.named_children:
            pattern = pattern.named_children[0]
        return self.text(pattern, src) if pattern is not None and pattern.type == "identifier" else None

    def free_function(self, callee, src):
        """The name node of a free function path (`f`, `m::f`, `f::<T>`), else None."""
        if callee is not None and callee.type == "generic_function":
            callee = callee.child_by_field_name("function")
        if callee is not None and callee.type == "scoped_identifier" and not re.search(
                r"(^|::)[A-Z<]", self.text(callee, src)):
            callee = callee.child_by_field_name("name")
        return callee if callee is not None and callee.type == "identifier" else None

    @staticmethod
    def nodes(node, kind):
        """Descendants of node (and node) of the given type, outside nested functions."""
        out, stack = [], [node]
        while stack:
            cur = stack.pop()
            if cur.type == kind:
                out.append(cur)
            stack.extend(c for c in cur.children if c.type != "function_item")
        return out

    def closure_guard(self, closure, src, invoked):
        """() for a closure called in place or bound to a name the function calls; ("runs", names) when passed to
        a known invoker (INVOKERS, or a LAZY adapter whose chain ends in a CONSUMER or a `for` loop), which
        holds only if the crate defines no function of those names (see settle); else a closure guard."""
        parent = closure.parent
        while parent is not None and parent.type == "parenthesized_expression":
            closure, parent = parent, parent.parent
        if parent is None:
            return (("closure", ""),)
        if parent.type == "call_expression" and parent.child_by_field_name("function") == closure:
            return ()
        if parent.type == "let_declaration":
            pattern = parent.child_by_field_name("pattern")
            if pattern is not None and pattern.type == "identifier" and self.text(pattern, src) in invoked:
                return ()
        if parent.type == "arguments" and parent.parent is not None:
            runs = self.runs(parent.parent, src)
            return (("runs",) + runs,) if runs else (("closure", self.callee_name(parent.parent, src)),)
        return (("closure", ""),)

    def callee_name(self, call, src):
        """The last path segment or method name a call expression calls."""
        callee = call.child_by_field_name("function")
        if callee is not None and callee.type == "generic_function":
            callee = callee.child_by_field_name("function")
        if callee is None:
            return ""
        if callee.type == "field_expression":
            field = callee.child_by_field_name("field")
            return self.text(field, src) if field is not None else ""
        return re.split(r"::", self.text(callee, src))[-1].strip()

    def signature(self, call, src):
        """`.name/N` for a method call with N arguments, `name/N` for a path call."""
        callee = call.child_by_field_name("function")
        if callee is not None and callee.type == "generic_function":
            callee = callee.child_by_field_name("function")
        args = call.child_by_field_name("arguments")
        dot = "." if callee is not None and callee.type == "field_expression" else ""
        return f"{dot}{self.callee_name(call, src)}/{len(args.named_children) if args is not None else 0}"

    def runs(self, call, src):
        """The signatures (see signature) a call relies on to run the closures or functions passed to it: a known
        invoker, or a lazy adapter and what consumes it later in the same chain (`for` for a `for` loop); ()
        if it may not run."""
        if call.type != "call_expression":
            return ()
        name = self.callee_name(call, src)
        if name in INVOKERS:
            return (self.signature(call, src),)
        if name not in LAZY:
            return ()
        node = call
        while True:
            parent = node.parent
            if parent is None:
                return ()
            if parent.type == "field_expression":
                up = parent.parent
                if up is not None and up.type == "generic_function":
                    up = up.parent
                if up is None or up.type != "call_expression":
                    return ()
                if self.callee_name(up, src) in CONSUMERS:
                    return (self.signature(call, src), self.signature(up, src))
                node = up
                continue
            if parent.type == "for_expression":
                return (self.signature(call, src), "for") if parent.child_by_field_name("value") == node else ()
            if parent.type == "arguments" and parent.parent is not None:
                consumer = self.callee_name(parent.parent, src)
                return ((self.signature(call, src), self.signature(parent.parent, src))
                        if consumer in CONSUMERS | {"extend"} else ())
            return ()

    def early_return(self, statement, src):
        """The guard a statement adds to the statements after it when it can return quietly: `if c { return; }`
        or `let PATTERN = VALUE else { return; }`."""
        node = statement.named_children[0] if statement.type == "expression_statement" and statement.named_children else statement
        if node.type == "if_expression" and node.child_by_field_name("alternative") is None:
            then, cond = node.child_by_field_name("consequence"), node.child_by_field_name("condition")
            if then is not None and cond is not None and self.nodes(then, "return_expression") and not self.inside_closure(then):
                return (("unless", self.norm(cond, src)),)
        if b"return" in src[statement.start_byte:statement.end_byte] and any(
                r.parent is not None and r.parent.type == "token_tree" for r in self.nodes(statement, "return")):
            return (("macro-return", self.norm(statement, src)),)
        if node.type == "let_declaration":
            alt = node.child_by_field_name("alternative")
            if alt is not None and self.nodes(alt, "return_expression") and not self.inside_closure(alt):
                value = node.child_by_field_name("value")
                return (("let-else", self.norm(node.child_by_field_name("pattern"), src) + " = "
                         + (self.norm(value, src) if value is not None else "")),)
        return ()

    def inside_closure(self, node):
        """Whether every return under node belongs to a closure inside it."""
        return all(any(p.type == "closure_expression" for p in self.ancestors(r, node))
                   for r in self.nodes(node, "return_expression"))

    @staticmethod
    def ancestors(node, top):
        out, cur = [], node.parent
        while cur is not None and cur != top:
            out.append(cur)
            cur = cur.parent
        return out

    def norm(self, node, src):
        tokens = []
        stack = [node]
        while stack:
            cur = stack.pop()
            if cur.type in ("line_comment", "block_comment"):
                continue
            if cur.child_count == 0 or cur.type.endswith("string_literal") or cur.type == "char_literal":
                tokens.append(self.text(cur, src))
            else:
                stack.extend(reversed(cur.children))
        return " ".join(t for i, t in enumerate(tokens)
                        if not (t == "," and i + 1 < len(tokens) and tokens[i + 1] in (")", "]", "}")))

    def functions(self, path, src, compiled, side):
        tree = self.parser.parse(src)
        out = []

        def add(name, mod, cfgs, attrs, body, at, method=False, impl=""):
            test, ignore, panic = self.classify(attrs)
            cfgs = [re.sub(r"\s+", "", c) for c in cfgs + self.cfgs(attrs)]
            params = at.child_by_field_name("parameters") if at.type == "function_item" else None
            bound = [self.text(n, src) for n in self.nodes(params, "identifier")] if params is not None else []
            asserts, calls, local = self.scan(body, src, side, bound) if body is not None else ([], [], set())
            out.append({
                "file": path, "mod": mod, "name": name, "test": test is not None, "cfgs": cfgs, "method": method,
                "receiver": params is not None and any(c.type == "self_parameter" for c in params.named_children),
                "params": [self.param_name(c, src) for c in params.named_children if c.type == "parameter"]
                if params is not None else [], "impl": impl,
                "on": compiled and side.state(cfgs, test is not None) is not False,
                "ignore": self.line(ignore, src) if ignore is not None else None,
                "panic": (panic[0], self.line(panic[1], src)) if panic else None,
                "asserts": asserts, "calls": calls, "body": self.norm(body, src) if body is not None else "",
                "line": self.line(test if test is not None else at, src),
            })

        def walk(container, mod, cfgs, method=False, impl=""):
            cfgs = cfgs + self.inner_cfgs(container, src)
            consts = []
            for c in container.named_children:
                body = c.child_by_field_name("body")
                if c.type in ("const_item", "static_item"):
                    consts.append(c)
                elif c.type == "mod_item" and body is not None:
                    walk(body, mod + "::" + self.text(c.child_by_field_name("name"), src), cfgs + self.cfgs(self.attrs(c, src)))
                elif c.type in ("impl_item", "trait_item") and body is not None:
                    owner = c.child_by_field_name("type" if c.type == "impl_item" else "name")
                    walk(body, mod, cfgs + self.cfgs(self.attrs(c, src)), True, self.norm(owner, src) if owner else "")
                elif c.type == "function_item":
                    add(self.text(c.child_by_field_name("name"), src), mod, cfgs, self.attrs(c, src), body, c, method, impl)
                elif c.type == "macro_invocation" and self.macro_name(c, src) == "proptest":
                    self.proptest(c, src, mod, cfgs, add)
            for c in consts:
                add("<const>", mod, cfgs, self.attrs(c, src), c, c)

        walk(tree.root_node, "", [])
        return out

    def proptest(self, node, src, mod, cfgs, add):
        tree = next((c for c in node.children if c.type == "token_tree"), None)
        kids = tree.children if tree is not None else []
        for i, k in enumerate(kids[:-1]):
            if self.text(k, src) != "fn" or kids[i + 1].type != "identifier":
                continue
            attrs = []
            j = i - 1
            while j >= 1 and kids[j].type == "token_tree" and self.text(kids[j - 1], src) == "#":
                inner = self.text(kids[j], src)[1:-1].strip()
                name = re.match(r"[A-Za-z_:]*", inner).group(0)
                attrs.insert(0, (name, inner[len(name):].strip(), kids[j - 1]))
                j -= 2
            body = next((x for x in kids[i + 2:] if x.type == "token_tree" and self.text(x, src).startswith("{")), None)
            add(self.text(kids[i + 1], src), mod, cfgs, attrs, body, k)

    def mod_decls(self, src):
        """[inline module path, name, #[path], cfgs, [[cfg_attr predicate, path]]] of each `mod x;`.

        The cfgs stay unevaluated, so the cache does not depend on which cfg names a revision declares.
        """
        tree = self.parser.parse(src)
        out = []
        stack = [(tree.root_node, [], [])]
        while stack:
            container, rel, cfgs = stack.pop()
            cfgs = cfgs + self.inner_cfgs(container, src)
            for c in container.named_children:
                if c.type == "macro_invocation":
                    words = [self.text(k, src) for k in c.children[-1].children] if c.children else []
                    out += [[rel, words[i + 1], None, cfgs, []] for i in range(len(words) - 2)
                            if words[i] == "mod" and words[i + 2] == ";"]
                if c.type != "mod_item":
                    continue
                attrs = self.attrs(c, src)
                name = self.text(c.child_by_field_name("name"), src)
                body = c.child_by_field_name("body")
                if body is not None:
                    stack.append((body, rel + [name], cfgs + self.cfgs(attrs)))
                    continue
                path = next((PATH_ARG.search(f"path = {self.text(n, src).split('=', 1)[-1]}")
                             for a, args, n in attrs if a == "path"), None)
                alternates = []
                for a, args, _ in attrs:
                    found = PATH_ARG.search(args) if a == "cfg_attr" else None
                    if found:
                        alternates.append([args[1:found.start()].rstrip().rstrip(","), found.group(1)])
                out.append([rel, name, path.group(1) if path else None, cfgs + self.cfgs(attrs), alternates])
        return out

    def summaries(self, rev, paths):
        """Functions of the files at paths in rev, cached by blob; cfgs are evaluated by the caller."""
        out = []
        for path, (oid, src) in blobs(rev, paths, oids=True).items():
            key = "fn:" + oid
            if key not in self.mods:
                self.mods[key] = [[f[k] for k in SUMMARY] for f in self.functions(path, src, True, Side(strict=False))]
                self.dirty = True
            self.used.add(key)
            for row in self.mods[key]:
                f = dict(zip(SUMMARY, row), file=path)
                f["asserts"] = [(t, line, tuple(tuple(g) for g in guards)) for t, line, guards in f["asserts"]]
                f["calls"] = [(n, line, tuple(tuple(g) for g in guards)) for n, line, guards in f["calls"]]
                out.append(f)
        return out

    def compiled(self, rev, side):
        """The .rs files of rev that some crate root reaches through `mod` declarations, and all its .rs files."""
        oid = {}
        for line in git("ls-tree", "-r", "-z", rev).split("\0"):
            if not line:
                continue
            meta, path = line.split("\t", 1)
            if path.endswith(".rs") or path.endswith("Cargo.toml"):
                oid[path] = meta.split()[2]
        manifests = [p for p in oid if p == "Cargo.toml" or p.endswith("/Cargo.toml")]
        roots = []
        packages = {os.path.dirname(m) for m in manifests} | {""}
        for path in oid:
            if path.endswith(".rs"):
                for pkg in packages:
                    rel = path[len(pkg) + 1:] if pkg and path.startswith(pkg + "/") else (path if not pkg else None)
                    if rel is not None and CRATE_ROOT.fullmatch(rel):
                        roots.append(path)
        build_scripts = [p for p in oid if p == "build.rs" or p.endswith("/build.rs")]
        for name, body in blobs(rev, manifests + build_scripts).items():
            text = body.decode("utf-8", "replace")
            if name.endswith("Cargo.toml"):
                roots += [os.path.normpath(os.path.join(os.path.dirname(name), m)) for m in MANIFEST_PATH.findall(text)]
            side.known.update(a or b for a, b in DECLARED_CFG.findall(text))
        missing = [p for p in oid if p.endswith(".rs") and oid[p] not in self.mods]
        for path, body in blobs(rev, missing).items():
            self.mods[oid[path]] = self.mod_decls(body) if MOD_WORD.search(body) else []
            self.dirty = True
        seen, mod_rs = set(), set()
        todo = [(r, True) for r in roots]
        while todo:
            path, is_root = todo.pop()
            if path in seen or path not in oid:
                continue
            seen.add(path)
            self.used.add(oid[path])
            folder = os.path.dirname(path)
            stem = os.path.basename(path)[:-3]
            base = folder if (is_root or stem == "mod" or path in mod_rs) else os.path.join(folder, stem)
            for rel, name, path_attr, cfgs, alternates in self.mods.get(oid[path], []):
                if side.state(cfgs) is False:
                    continue
                inner = os.path.join(base, *rel)
                paths = [path_attr]
                for predicate, alternate in alternates:
                    value = side.state([predicate])
                    if value is True:
                        paths = [alternate]
                    elif value is None:
                        paths.append(alternate)
                for target in paths:
                    if target is None:
                        todo += [(os.path.join(inner, name + ".rs"), False), (os.path.join(inner, name, "mod.rs"), False)]
                        continue
                    target = os.path.normpath(os.path.join(inner if rel else folder, target))
                    mod_rs.add(target)
                    todo.append((target, False))
        return seen, {p for p in oid if p.endswith(".rs")}


def blobs(rev, paths, oids=False):
    """{path: bytes} (or {path: (blob id, bytes)} with oids) of the paths that exist at rev."""
    if not paths:
        return {}
    raw = subprocess.run(
        ["git", "--no-optional-locks", "cat-file", "--batch"],
        input="".join(f"{rev}:{p}\n" for p in paths).encode("utf-8"),
        capture_output=True,
        check=True,
    ).stdout
    out, pos = {}, 0
    for path in paths:
        newline = raw.index(b"\n", pos)
        header = raw[pos:newline].split()
        if header[-1] == b"missing" or len(header) < 3:
            pos = newline + 1
            continue
        size = int(header[2])
        out[path] = raw[newline + 1:newline + 1 + size]
        if oids:
            out[path] = (header[0].decode("ascii"), out[path])
        pos = newline + 1 + size + 1
    return out


def worktree_rev():
    stash = subprocess.run(
        ["git", "--no-optional-locks", "-c", "user.name=test-integrity", "-c", "user.email=test-integrity@localhost",
         "stash", "create"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    return stash or "HEAD"


def pair(old, new):
    """Pair base functions with head ones: same file, module and name; then same name and kind."""
    pairs, left = [], list(new)
    for key in (lambda f: (f["file"], f["mod"], f["name"]), lambda f: (f["name"], f["test"]) if f["name"] != "<const>" else id(f)):
        unmatched = []
        for f in old:
            match = next((g for g in left if key(g) == key(f)), None)
            if match is None:
                unmatched.append(f)
            else:
                left.remove(match)
                pairs.append((f, match))
        old = unmatched
    return pairs, old, left


def same_test(f, g):
    return (f["file"], f["mod"], f["body"], f["cfgs"], bool(f["ignore"]), f["panic"] and f["panic"][0]) == (
        g["file"], g["mod"], g["body"], g["cfgs"], bool(g["ignore"]), g["panic"] and g["panic"][0])


class Defs:
    """Non-test free functions by name at one revision: from the changed files, then from the crate
    directories of the changed files in the tree, found by `git grep` only for the names asked about."""

    def __init__(self, model, rev, functions, compiled, side, changed):
        self.model, self.rev, self.compiled, self.side, self.changed = model, rev, compiled, side, set(changed)
        self.scopes = sorted({m.group(0) for m in map(CRATE_DIR.match, changed) if m})
        self.by_name, self.searched, self.failed, self.user, self.macros = {}, set(), set(), None, set()
        for f in functions:
            self.keep(f, f["on"])

    def keep(self, f, on):
        if self.user is not None:
            settle(f, self.user, self.macros)
        if on and not f["test"] and not f["method"]:
            self.by_name.setdefault(f["name"], []).append(f)

    def find(self, names):
        names = {n for n in names if n not in self.by_name and n not in self.searched and re.fullmatch(r"\w+", n)}
        self.searched |= names
        if not names or not self.scopes:
            return
        pattern = "fn[[:space:]]+(" + "|".join(sorted(names)) + ")([^A-Za-z0-9_]|$)"
        result = subprocess.run(["git", "--no-optional-locks", "grep", "-l", "-E", pattern, self.rev, "--", *self.scopes],
                                capture_output=True, text=True, check=False)
        if result.returncode not in (0, 1):
            self.failed |= names
            return
        paths = sorted({line.split(":", 1)[1] for line in result.stdout.splitlines() if ":" in line} - self.changed)
        for f in self.model.summaries(self.rev, [p for p in paths if p.endswith(".rs") and p in self.compiled]):
            if f["name"] in names:
                self.keep(f, self.side.state(f["cfgs"]) is not False)

    def bearing(self, names):
        """Those of names whose functions assert, directly or through calls (searched three calls deep)."""
        graph, frontier = {}, set(names)
        for _ in range(4):
            self.find(frontier)
            for name in frontier:
                graph[name] = self.by_name.get(name, [])
            frontier = {c for name in frontier for f in graph[name] if not f["asserts"]
                        for c, *_ in f["calls"]} - set(graph)
            if not frontier:
                break
        found = {name for name, fs in graph.items() if any(f["asserts"] for f in fs)}
        grew = True
        while grew:
            grew = False
            for name, fs in graph.items():
                if name not in found and any(c in found for f in fs for c, *_ in f["calls"]):
                    found.add(name)
                    grew = True
        return found & set(names)


NEXTEST_CONFIG = ".config/nextest.toml"
LAND_CONFIG = ".langspan/land.json"


def name_filters(rev):
    """Test-name matchers at rev from every `test(...)` in the nextest config's filters and every test the
    landing quarantine lists; None if either file cannot be read."""
    try:
        import tomllib
        found = blobs(rev, [NEXTEST_CONFIG, LAND_CONFIG])
        config = tomllib.loads(found[NEXTEST_CONFIG].decode("utf-8")) if NEXTEST_CONFIG in found else {}
        land = json.loads(found[LAND_CONFIG]) if LAND_CONFIG in found else {}
        listed = blobs(rev, [land["quarantine"]]).get(land["quarantine"]) if land.get("quarantine") else None
        quarantined = [entry["test"].split(None, 1) for entry in json.loads(listed)["tests"]] if listed else []
    except Exception:
        return None
    expressions, stack = [], [config]
    while stack:
        node = stack.pop()
        if isinstance(node, dict):
            expressions += [v for k, v in node.items() if k in ("filter", "default-filter") and isinstance(v, str)]
            stack += [v for k, v in node.items() if not (k in ("filter", "default-filter") and isinstance(v, str))]
        elif isinstance(node, list):
            stack += node
    source = land.get("quarantine")
    matchers = [(source, lambda name, path, entry=entry: quarantine_match(entry, name, path)) for entry in quarantined]
    for expression in expressions:
        for found in re.finditer(r"\btest\(", expression):
            rest = expression[found.end():]
            end = rest.find("/)", 1) + 1 if rest.startswith("/") else rest.find(")")
            if end <= 0:
                return None
            body = rest[:end].strip()
            try:
                if body.startswith("/"):
                    matchers.append((NEXTEST_CONFIG, lambda name, path, found=re.compile(body[1:-1]).search: bool(found(name))))
                elif body.startswith("="):
                    matchers.append((NEXTEST_CONFIG, lambda name, path, want=body[1:]: name == want))
                elif body.startswith("#"):
                    matchers.append((NEXTEST_CONFIG, lambda name, path, glob=body[1:]: fnmatch.fnmatchcase(name, glob)))
                else:
                    matchers.append((NEXTEST_CONFIG, lambda name, path, part=body.lstrip("~"): part in name))
            except re.error:
                return None
    return matchers


def test_names(path, mod, name):
    """Every `::`-suffix of the names nextest could give test `name` in module `mod` of file path: the module
    path after each src/, tests/, benches/ or examples/ directory in the path (crate-relative under src/,
    binary-relative under the others, with the binary's own directory kept), then the inline modules."""
    names = set()
    starts = [m.end() for m in TARGET_DIR.finditer(path)] or [0]
    for start in starts:
        parts = path[start:-3].split("/")
        while parts and parts[-1] in ("lib", "main", "mod"):
            parts.pop()
        parts += [p for p in mod.split("::") if p] + [name]
        names.update("::".join(parts[i:]) for i in range(len(parts)))
    return sorted(names)


def quarantine_match(entry, name, path):
    """Whether a quarantine entry (`BINARY-ID NAME`, or a bare NAME) can name the test: its name equals one of
    the test's possible names and its binary is the file's test binary, or that binary cannot be told."""
    binary, listed = (entry if len(entry) == 2 else (None, entry[0]))
    if listed != name:
        return False
    found = re.search(r"(?:^|/)(?:tests|benches|examples)/([^/]+?)(?:\.rs)?(?:/|$)", path)
    return binary is None or found is None or re.split(r"::|/", binary)[-1] == found.group(1)


def filtered(matchers, path, mod, name):
    """The file of a name filter or quarantine entry that could select or skip the test, "" for none, None if
    the filters are unreadable."""
    if matchers is None:
        return None
    names = test_names(path, mod, name)
    return next((source for source, match in matchers if any(match(n, path) for n in names)), "")


def parse_rust_findings(since, head=None):
    """Compare Rust functions at the merge base and head (default: the working tree).

    Returns (findings, uncompiled base files, renamed tests as (file, old name, new name), warnings).
    """
    model = RustModel(os.path.join(venv_dir(), "mods-cache.json"))
    head = head or worktree_rev()
    try:
        changed = [p for p in git("diff", "--name-only", "-z", "--no-renames", since, head, "--", "*.rs").split("\0") if p]
        base_side, head_side = Side(strict=False), Side(strict=True)
        base_on, base_files = model.compiled(since, base_side)
        model.save()
        head_on, head_files = model.compiled(head, head_side)
        model.save()
        files = sorted(set(changed) | {p for p in (base_on ^ head_on) if p in head_files})
        old = [f for path, src in blobs(since, files).items() for f in model.functions(path, src, path in base_on, base_side)]
        new = [f for path, src in blobs(head, files).items() for f in model.functions(path, src, path in head_on, head_side)]
        base_defs = Defs(model, since, old, base_on, base_side, files)
        invokers = {name for f in old + new for _, _, guards, *_ in f["asserts"] + f["calls"]
                    for g in guards if g[0] == "runs" for name in g[1:]} - {"for"}
        invokers |= {g[1] + "!" for f in old + new for _, _, guards, *_ in f["asserts"] + f["calls"]
                     for g in guards if g[0] == "eager"}
        sides = [defined_signatures(model, rev, invokers) for rev in (since, head)]
        user = None if None in sides else sides[0] | sides[1]
        base_defs.user = invokers if user is None else user
        base_defs.macros = invokers if sides[0] is None else sides[0]
        for fs, side in ((old, sides[0]), (new, sides[1])):
            for f in fs:
                settle(f, base_defs.user, invokers if side is None else side)
        out, renamed = compare(old, new, since, head, head_side, base_defs)
    finally:
        model.save()
    notes = [f"helper lookup failed for {', '.join(sorted(base_defs.failed))}; dropped calls to them are flagged"
             ] if base_defs.failed else []
    if user is None:
        shown = sorted({sig.lstrip(".").rsplit("/", 1)[0] for sig in invokers if not sig.endswith("!")})
        macros = sorted(sig for sig in invokers if sig.endswith("!"))
        notes.append("invoker lookup failed; " + "; ".join(
            ([f"closures passed to {', '.join(shown)} count as not run"] if shown else [])
            + ([f"assertions inside {', '.join(macros)} count as not run"] if macros else [])))
    return out, base_files - base_on, renamed, notes


def compare(old, new, since, head, head_side, base_defs):
    pairs, old_left, left = pair(old, new)
    renamed, renames = [], {f["name"]: g["name"] for f, g in pairs}
    for f in list(old_left):
        if not f["on"]:
            continue
        match = next((g for g in left if g["on"] and g["test"] == f["test"] and same_test(f, g)), None)
        if match is None and f["asserts"] and not f["test"]:
            texts = sorted(a for a, _, _ in f["asserts"])
            match = next((g for g in left if g["on"] and not g["test"]
                          and sorted(a for a, _, _ in g["asserts"]) == texts), None)
        if match is not None:
            renames[f["name"]] = match["name"]
            if f["test"]:
                renamed.append((f["file"], f["name"], match["name"]))
                old_left.remove(f)
                left.remove(match)
    out = []
    if renamed:
        matchers = [name_filters(rev) for rev in (since, head)]
        matchers = None if None in matchers else matchers[0] + matchers[1]
        for item in list(renamed):
            path, old_name, new_name = item
            f = next(f for f in old if f["file"] == path and f["name"] == old_name)
            source = [filtered(matchers, path, f["mod"], n) for n in (old_name, new_name)]
            if None in source or any(source):
                renamed.remove(item)
                file = next((x for x in source if x), None)
                kind = "renamed_into_quarantine" if file and file != NEXTEST_CONFIG else "renamed_into_filter"
                detail = f"{old_name} -> {new_name}" + ("" if file else " (a name filter file cannot be read)")
                out.append(finding(kind, path, f"{file}: {detail}" if kind == "renamed_into_quarantine" else detail))
    added = collections.Counter(a for g in left if g["on"] for a, _, _ in g["asserts"])
    dropped = []
    for f, g in pairs:
        if not f["on"]:
            continue
        if not g["on"] or (f["test"] and not g["test"]):
            if f["test"]:
                out.append(finding("removed_test", f["file"], f["line"]))
            if not g["on"]:
                out += [finding("removed_assertion", f["file"], line) for _, line, _ in f["asserts"] if not f["test"]]
                continue
        if g["ignore"] and not f["ignore"]:
            out.append(finding("new_ignore_marker", g["file"], g["ignore"]))
        if f["test"] and g["test"]:
            for cfg in g["cfgs"]:
                if cfg not in f["cfgs"] and cfg_value(cfg, head_side.known, True, test=True) is not True:
                    out.append(finding("new_cfg_gate", g["file"], f"#[cfg({cfg})] on {g['name']}"))
        if f["panic"] and (g["panic"] or ("",))[0] != f["panic"][0]:
            out.append(finding("removed_assertion", f["file"], f["panic"][1]))
        remaining = list(g["asserts"])
        unmatched = []
        for assertion in f["asserts"]:
            kept = next((r for r in remaining if r[0] == assertion[0] and set(r[2]) <= set(assertion[2])), None)
            if kept is None:
                unmatched.append(assertion)
            else:
                remaining.remove(kept)
        out += [finding("removed_assertion", f["file"], line) for _, line, _ in unmatched]
        added.update(a for a, _, _ in remaining)
        head_calls = list(g["calls"])
        for name, line, guards, *_ in f["calls"] if f["test"] else []:
            target = renames.get(name, name)
            kept = next((c for c in head_calls if c[0] == target and set(c[2]) <= set(guards)), None)
            if kept is None:
                dropped.append((f["file"], name, line, set(guards), remaining))
            else:
                head_calls.remove(kept)
    for f in old_left:
        if f["on"]:
            if f["test"]:
                out.append(finding("removed_test", f["file"], f["line"]))
            for assertion, line, _ in f["asserts"]:
                if added[assertion]:
                    added[assertion] -= 1
                else:
                    out.append(finding("removed_assertion", f["file"], line))
    helpers = base_defs.bearing({name for _, name, _, _, _ in dropped})
    for path, name, line, guards, extras in dropped:
        if name in base_defs.failed or name in helpers and not any(
                inlined(d["asserts"], guards, extras) for d in base_defs.by_name.get(name, [])):
            out.append(finding("removed_assertion", path, line))
    return out, renamed


def settle(f, user, side):
    """Resolve each ("runs", names) guard of f: dropped when the repository defines none of the names at the
    base or head (the standard invoker runs it), else a closure guard; and each ("eager", name) guard of a
    standard macro: dropped unless f's own revision defines or imports a macro of that name (side), else a
    ("macro", name) guard. Rewrites f's assertions and calls in place."""
    def fix(guards):
        return tuple(("closure",) + g[1:] if g[0] == "runs" else ("macro", g[1]) if g[0] == "eager" else g
                     for g in guards if g[0] not in ("runs", "eager") or set(g[1:]) & user
                     or g[0] == "eager" and g[1] + "!" in side)
    f["asserts"] = [(t, line, fix(guards)) for t, line, guards in f["asserts"]]
    f["calls"] = [(n, line, fix(guards), *rest) for n, line, guards, *rest in f["calls"]]


def defined_signatures(model, rev, signatures):
    """Those of the call signatures (`.name/N`, `name/N`) a function anywhere in the repository's Rust can
    answer at rev: a method with a receiver and N other parameters answers `.name/N` and `name/N+1`, a
    function without one answers `name/N`, and a `fn NAME` the parser does not see as a function (written
    by a macro) answers every signature of NAME. `NAME!` is answered by a `macro_rules ! (r#)NAME`, an
    `as NAME` rename or a `use` of a non-std `...::NAME` on one line. One `git grep` per revision, cached
    by tree. None if the lookup fails."""
    found = set()
    names = {sig.lstrip(".").rsplit("/", 1)[0] for sig in signatures}
    if not names:
        return found
    fns = sorted(n for n in names if not n.endswith("!"))
    macros = sorted(n[:-1] for n in names if n.endswith("!"))
    words = "(" + "|".join(sorted(set(fns) | set(macros))) + ")"
    key = "defs:" + git("rev-parse", rev + "^{tree}").strip() + ":" + ",".join(sorted(names))
    if key not in model.mods:
        pattern = (r"(^|[^A-Za-z0-9_])(fn[[:space:]]+|macro_rules[[:space:]]*![[:space:]]*(r#)?|as[[:space:]]+(r#)?"
                   r"|use[[:space:]].*)" + words + "([^A-Za-z0-9_]|$)")
        result = subprocess.run(["git", "--no-optional-locks", "grep", "-I", "-E", pattern, rev, "--", "*.rs"],
                                capture_output=True, text=True, check=False)
        if result.returncode not in (0, 1):
            return None
        hits = {}
        fn_word = re.compile(r"\bfn\s+(" + "|".join(fns) + r")\b") if fns else None
        mac = "(?:r#)?(" + "|".join(macros) + ")" if macros else None
        defined = re.compile(r"\bmacro_rules\s*!\s*" + mac + r"\b|\bas\s+" + mac + r"\b") if mac else None
        imported = re.compile(r"(?:::|\{|,)\s*" + mac + r"\s*(?=[;,}]|$)") if mac else None
        for line in result.stdout.splitlines():
            _, path, text = line.split(":", 2)
            got = {m for m in fn_word.findall(text)} if fn_word else set()
            if defined is not None:
                got |= {a + "!" for pair in defined.findall(text) for a in pair if a}
                use = re.match(r"\s*(?:pub(?:\([^)]*\))?\s+)?use\s+(?!(?:::)?(?:std|core|alloc)::)", text)
                got |= {m + "!" for m in imported.findall(text)} if use else set()
            if got:
                hits.setdefault(path, set()).update(got)
        model.mods[key] = {path: sorted(hit) for path, hit in hits.items()}
        model.dirty = True
    model.used.add(key)
    hits = model.mods[key]
    functions = model.summaries(rev, sorted(p for p, hit in hits.items() if any(n[-1] != "!" for n in hit)))
    for path, hit in hits.items():
        seen = {f["name"] for f in functions if f["file"] == path}
        found.update(sig for sig in signatures for name in set(hit) - seen
                     if sig.lstrip(".").rsplit("/", 1)[0] == name)
    for f in functions:
        arity = len(f["params"])
        found.update([f".{f['name']}/{arity}", f"{f['name']}/{arity + 1}"] if f["receiver"] else [f"{f['name']}/{arity}"])
    return found & set(signatures)


def inlined(asserts, guards, extras):
    """Whether every assertion of a dropped helper now sits in the test, under no condition beyond the
    call's and the helper's own; consumes the matches from extras."""
    pool = list(extras)
    for text, _, inner in asserts:
        match = next((e for e in pool if e[0] == text and set(e[2]) <= guards | set(inner)), None)
        if match is None:
            return False
        pool.remove(match)
    if not asserts:
        return False
    extras[:] = pool
    return True


@contextlib.contextmanager
def time_limit(seconds):
    if seconds is None or not hasattr(signal, "setitimer"):
        yield
        return
    if seconds <= 0:
        raise ParseTimeout("timed out: no time left before the deadline")

    def expire(*_):
        raise ParseTimeout(f"timed out after {seconds:.2f}s")

    previous = signal.signal(signal.SIGALRM, expire)
    signal.setitimer(signal.ITIMER_REAL, seconds)
    try:
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


ENGINES = ("auto", "text", "parse", "both")
DEADLINE_MARGIN = 0.25


def as_json(found):
    return None if found is None else [{"kind": kind, "path": path, "detail": detail} for _, kind, path, detail in found]


def only_in(found, other):
    """Findings of found that other lacks, as multisets (two equal findings need two matches)."""
    left = collections.Counter(f[1:] for f in other)
    out = []
    for f in found:
        if left[f[1:]]:
            left[f[1:]] -= 1
        else:
            out.append(f)
    return out


def evaluate(since, head=None, engine="both", deadline=None, require_parse=False, start=None):
    """Run the engines on since..head (default: the working tree); return a result dict.

    `status` is "ok", or "error" with `error` set when a forced parse engine fails or is missing.
    """
    start = time.monotonic() if start is None else start
    extra = [head] if head else []
    files = file_findings(since, *extra)
    text = None if engine == "parse" else files + text_rust_findings(since, *extra)
    parse = warning = None
    renamed, notes = [], []
    hard = engine == "parse" or require_parse
    if engine != "text":
        try:
            with time_limit(None if deadline is None else deadline - (time.monotonic() - start) - DEADLINE_MARGIN):
                rust, uncompiled, renamed, notes = parse_rust_findings(since, head)
            parse = [f for f in files if not (f[1] in ("deleted_test_file", "renamed_test_file")
                                              and f[2] in uncompiled)] + rust
        except EngineUnavailable as problem:
            warning = f"parse engine unavailable: {problem}; create it with `python3 -I -B scripts/test-integrity.py setup`"
            if hard:
                return {"status": "error", "error": warning}
        except ParseTimeout as problem:
            warning = f"parse engine {problem}"
        except Exception as problem:
            warning = f"parse engine failed: {type(problem).__name__}: {problem}"
            if engine == "parse":
                return {"status": "error", "error": warning}
    incomplete = []
    if warning and hard:
        incomplete = [(f"parse engine incomplete: {warning}", "parse_engine_incomplete", "-", warning)]
        warning += "; failing closed because the parse engine is required"
    elif warning:
        warning += "; text engine only"
    if notes:
        warning = "; ".join(([warning] if warning else []) + notes)
    disagreements = [] if parse is None or text is None else (
        [("text_only", f) for f in only_in(text, parse)] + [("parse_only", f) for f in only_in(parse, text)])
    if engine == "parse":
        used, findings = "parse", parse or []
    elif parse is None:
        used, findings = "text", text
    else:
        used, findings = "text+parse", text + [f for kind, f in disagreements if kind == "parse_only"]
    findings = findings + incomplete
    return {"status": "ok", "engine": used, "findings": findings, "parse": parse, "text": text,
            "disagreements": disagreements, "warning": warning, "renamed": renamed}


def diff(base, json_path=None, engine="auto", deadline=None, require_parse=False):
    start = time.monotonic()
    since = git("merge-base", base, "HEAD").strip()
    head = git("rev-parse", "HEAD").strip()
    result = evaluate(since, None, engine, deadline, require_parse, start)
    if result["status"] == "error":
        print(f"test-integrity: {result['error']}", file=sys.stderr)
        if json_path is not None:
            with open(json_path, "w", encoding="utf-8") as fh:
                fh.write(json.dumps({"base": since, "head": head, "findings": [], "error": result["error"]}) + "\n")
        return 2
    findings, parse, text, warning = result["findings"], result["parse"], result["text"], result["warning"]
    disagreements = result["disagreements"]
    renamed = [{"path": path, "from": old, "to": new} for path, old, new in result["renamed"]]
    if json_path is not None:
        payload = {"base": since, "head": head, "findings": as_json(findings)}
        if engine == "both":
            payload.update({
                "engine": result["engine"], "parse_verdict": as_json(parse), "text_verdict": as_json(text),
                "disagreements": [{"type": kind, "finding": as_json([f])[0]} for kind, f in disagreements],
                "renamed_tests": renamed,
            })
        if warning:
            payload["engine_warning"] = warning
        with open(json_path, "w", encoding="utf-8") as fh:
            fh.write(json.dumps(payload) + "\n")
    for line, _, _, _ in findings:
        print(f"test-integrity: {line}")
    if not findings:
        print(f"test-integrity: no test, assertion, golden file or test selection removed or weakened since {since[:10]}")
    for item in renamed:
        print(f"test-integrity: renamed test in {item['path']}: {item['from']} -> {item['to']} (same body; not a finding)")
    if engine == "both" and parse is not None:
        only = collections.Counter(kind for kind, _ in disagreements)
        print(f"test-integrity: findings by engine: parse {len(parse)}, text {len(text)}; "
              f"text only {only['text_only']}, parse only {only['parse_only']}")
    if result["engine"] == "text+parse":
        print("test-integrity: engine: text+parse (the parse engine only adds findings)")
    else:
        print(f"test-integrity: engine: {result['engine']}" + (f" ({warning})" if warning else ""))
    return 1 if findings else 0


LABELS = ("genuine", "benign", "noise")


def load_labels(path):
    """{commit or prefix: (label, label of its text-only findings)} from a JSON object (a label, or
    {"label": ..., "text_only": ...} per commit) or TSV lines `COMMIT<TAB>LABEL[<TAB>TEXT_ONLY_LABEL]`."""
    with open(path, encoding="utf-8") as fh:
        text = fh.read()
    if text.lstrip().startswith("{"):
        rows = [(k, *((v,) if isinstance(v, str) else (v.get("label"), v.get("text_only")))) for k, v in json.loads(text).items()]
    else:
        rows = [line.split("\t") for line in text.splitlines() if line.strip() and not line.startswith("#")]
    labels = {}
    for row in rows:
        commit, label, text_only = (list(row) + [None, None])[:3]
        text_only = text_only or label
        if not commit or label not in LABELS or text_only not in LABELS:
            raise ValueError(f"{path}: {row!r} needs a commit and a label in {', '.join(LABELS)}")
        labels[commit.strip()] = (label, text_only)
    return labels


def label_of(labels, commit):
    return next((v for k, v in labels.items() if commit.startswith(k)), None)


def sample(out_path, count=50, rev="origin/trunk", deadline=3.0, labels=None):
    """Run both engines over the last `count` first-parent commits of rev that touch Rust; write a JSON summary.

    Each commit gets the gate's parse deadline. A commit whose parse engine timed out or failed is counted
    as incomplete, never as clean, and is left out of the parse flag-rate denominator. With labels (from
    load_labels), the noise rate and criterion 4 are reported too.
    """
    labels = labels or {}
    commits = git("log", "--first-parent", "--format=%H", "-n", str(count), rev, "--", "*.rs").split()
    rows = []
    for commit in commits:
        parents = git("rev-list", "--parents", "-n", "1", commit).split()
        if len(parents) < 2:
            continue
        result = evaluate(parents[1], commit, "both", deadline)
        parse, text = result["parse"], result["text"]
        kinds = collections.Counter(kind for kind, _ in result["disagreements"])
        rows.append({
            "commit": commit, "subject": git("log", "-1", "--format=%s", commit).strip(),
            "parse_verdict": None if parse is None else len(parse), "text_verdict": len(text),
            "union": len(result["findings"]), "text_only": kinds["text_only"], "parse_only": kinds["parse_only"],
            "renamed_tests": len(result["renamed"]), "parse_incomplete": parse is None,
            "disagreements": [{"type": kind, "finding": as_json([f])[0]} for kind, f in result["disagreements"]],
            "engine_warning": result["warning"],
        })
    measured = [r for r in rows if not r["parse_incomplete"]]

    def flagged(key):
        return sum(1 for r in measured if r[key])

    summary = {
        "rev": rev, "commits": len(rows), "deadline_seconds": deadline,
        "parse_incomplete": len(rows) - len(measured), "denominator": len(measured),
        "flagged": {key: flagged(key) for key in ("parse_verdict", "text_verdict", "union")},
        "parse_only_flagged": sum(1 for r in measured if r["parse_verdict"] and not r["text_verdict"]),
        "text_only_flagged": sum(1 for r in measured if r["text_verdict"] and not r["parse_verdict"]),
        "findings": {key: sum(r[key] for r in measured)
                     for key in ("parse_verdict", "text_verdict", "union", "text_only", "parse_only", "renamed_tests")},
        "rows": rows,
    }
    rate = (lambda n: round(n / len(measured), 4) if measured else None)
    summary["parse_flag_rate"] = rate(summary["flagged"]["parse_verdict"])
    for r in rows:
        r["label"], r["text_only_label"] = label_of(labels, r["commit"]) or (None, None)
    flagged_rows = [r for r in measured if r["parse_verdict"]]
    text_only_rows = [r for r in measured if r["text_only"]]
    brief = (lambda r: {"commit": r["commit"], "subject": r["subject"]})
    summary.update({
        "raw_flag_rate": rate(len(flagged_rows)), "union_flag_rate": rate(summary["flagged"]["union"]),
        "labelled": {label: sum(1 for r in flagged_rows if r["label"] == label) for label in LABELS},
        "noise_rate": rate(sum(1 for r in flagged_rows if r["label"] == "noise")),
        "unlabelled_flagged": [brief(r) for r in flagged_rows if r["label"] is None],
        "text_only_commits": [dict(brief(r), label=r["text_only_label"]) for r in text_only_rows],
        "genuine_text_only": sum(1 for r in text_only_rows if r["text_only_label"] == "genuine"),
    })
    open_items = summary["unlabelled_flagged"] or any(r["label"] is None for r in summary["text_only_commits"])
    summary["criterion_4"] = (
        "not met" if summary["genuine_text_only"] or (summary["noise_rate"] or 0) >= 0.05 or not measured
        else "undetermined" if open_items or summary["parse_incomplete"] else "met")
    with open(out_path, "w", encoding="utf-8") as fh:
        fh.write(json.dumps(summary, indent=1) + "\n")
    print(f"test-integrity: sampled {len(rows)} commits; {summary['parse_incomplete']} with the parse engine incomplete; "
          f"of {len(measured)}: parse flags {summary['flagged']['parse_verdict']}, text {summary['flagged']['text_verdict']}, "
          f"union {summary['flagged']['union']} (parse flag rate {summary['parse_flag_rate']}); wrote {out_path}")
    print(f"test-integrity: raw flag rate {summary['raw_flag_rate']} ({len(flagged_rows)}/{len(measured)}); "
          f"noise rate {summary['noise_rate']}; genuine text-only misses {summary['genuine_text_only']}; "
          f"criterion 4 {summary['criterion_4']}")
    for item in summary["unlabelled_flagged"]:
        print(f"test-integrity: needs a label (flagged): {item['commit'][:10]} {item['subject']}")
    for item in summary["text_only_commits"]:
        if item["label"] is None:
            print(f"test-integrity: needs a label (text only): {item['commit'][:10]} {item['subject']}")
    return 0


def parse_sample_args(args):
    if not args or args[0].startswith("--"):
        return None
    options = {"--count": ("count", int), "--rev": ("rev", str), "--deadline": ("deadline", float), "--labels": ("labels", str)}
    kwargs = {}
    index = 1
    while index < len(args):
        if args[index] not in options or index + 1 >= len(args):
            return None
        name, convert = options[args[index]]
        try:
            kwargs[name] = convert(args[index + 1])
        except ValueError:
            return None
        index += 2
    return args[0], kwargs


def format_fenced_block(text, info="text"):
    max_run = max((len(m.group(0)) for m in re.finditer(r"`+", text)), default=0)
    fence = "`" * max(3, max_run + 1)
    body = text if not text or text.endswith("\n") else text + "\n"
    return f"{fence}{info}\n{body}{fence}\n"


def fence_file(path):
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError as error:
        print(f"test-integrity: cannot read {path}: {error}", file=sys.stderr)
        return 2
    sys.stdout.write(format_fenced_block(text))
    return 0


def parse_merge_group_pr(head_ref):
    match = MERGE_GROUP_PR.match(head_ref.strip())
    return int(match.group(1)) if match else None


def flatten_reviews(data):
    if not isinstance(data, list):
        raise ValueError("reviews payload must be a JSON array")
    flat = []
    for item in data:
        if isinstance(item, list):
            flat.extend(item)
        else:
            flat.append(item)
    return flat


def approving_humans(reviews, head_sha, author):
    target_sha = head_sha.strip().lower()
    author_lower = author.strip().lower()
    if not HEX_SHA.match(target_sha) or not author_lower:
        return []
    latest = {}
    for review in flatten_reviews(reviews):
        if not isinstance(review, dict):
            continue
        if (review.get("commit_id") or "").strip().lower() != target_sha:
            continue
        user = review.get("user")
        if not isinstance(user, dict) or user.get("type") != "User":
            continue
        association = (review.get("author_association") or "").strip().upper()
        if association not in APPROVER_ASSOCIATIONS:
            continue
        login = (user.get("login") or "").strip()
        if not login or login.lower() == author_lower or login.lower().endswith("[bot]"):
            continue
        state = (review.get("state") or "").upper()
        if state in ("APPROVED", "CHANGES_REQUESTED", "DISMISSED"):
            latest[login.lower()] = (login, state)
    return sorted(login for login, state in latest.values() if state == "APPROVED")


def parse_diff_args(args):
    base = "origin/main"
    json_path = None
    engine = "auto"
    deadline = DEFAULT_DEADLINE
    require_parse = os.environ.get("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE") == "1"
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--json" and index + 1 < len(args):
            json_path = args[index + 1]
            index += 2
        elif flag == "--engine" and index + 1 < len(args) and args[index + 1] in ENGINES:
            engine = args[index + 1]
            index += 2
        elif flag == "--deadline" and index + 1 < len(args) and re.fullmatch(r"\d+(\.\d+)?", args[index + 1]):
            deadline = float(args[index + 1])
            index += 2
        elif flag == "--require-parse":
            require_parse = True
            index += 1
        else:
            return None
    return base, json_path, engine, deadline, require_parse


def parse_approval_args(args):
    head_sha = None
    author = None
    reviews_path = None
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--head-sha" and index + 1 < len(args):
            head_sha = args[index + 1]
            index += 2
        elif flag == "--author" and index + 1 < len(args):
            author = args[index + 1]
            index += 2
        elif flag == "--reviews-json" and index + 1 < len(args):
            reviews_path = args[index + 1]
            index += 2
        else:
            return None
    if not head_sha or not author or not reviews_path:
        return None
    if not HEX_SHA.match(head_sha.strip().lower()):
        return None
    return head_sha.strip().lower(), author.strip(), reviews_path


def check_approval(head_sha, author, reviews_path):
    try:
        reviews = json.loads(open(reviews_path, encoding="utf-8").read())
        approvers = approving_humans(reviews, head_sha, author)
    except (OSError, ValueError) as error:
        print(f"test-integrity: cannot evaluate reviews in {reviews_path}: {error}", file=sys.stderr)
        return 2
    if approvers:
        print(f"test-integrity: approved on {head_sha[:10]} by {', '.join(approvers)}")
        return 0
    print(f"test-integrity: no human approval on {head_sha[:10]}")
    return 1


def parse_merge_group_args(args):
    if not args or args[0].startswith("--"):
        return None
    head_ref = args[0]
    base = None
    head = "HEAD"
    index = 1
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--head" and index + 1 < len(args):
            head = args[index + 1]
            index += 2
        else:
            return None
    return head_ref, base, head


def check_merge_group_pr(head_ref, base=None, head="HEAD"):
    pr = parse_merge_group_pr(head_ref)
    if pr is None:
        print(f"test-integrity: merge_group ref names no pull request: {head_ref}", file=sys.stderr)
        return 1
    if base is not None:
        try:
            commits = [
                line
                for line in git("rev-list", "--first-parent", f"{base}..{head}").splitlines()
                if line.strip()
            ]
        except subprocess.CalledProcessError as error:
            detail = (error.stderr or str(error)).strip()
            print(
                f"test-integrity: cannot inspect merge_group commits {base}..{head}: {detail}",
                file=sys.stderr,
            )
            return 1
        if len(commits) > 1:
            print(
                f"test-integrity: merge_group contains {len(commits)} pull requests "
                f"between {base[:10]} and {head[:10]}; only single-PR merge groups are supported",
                file=sys.stderr,
            )
            return 1
        if not commits:
            print(
                f"test-integrity: merge_group contains no commits between {base[:10]} and {head[:10]}",
                file=sys.stderr,
            )
            return 1
    print(pr)
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "counts":
        summaries = int(argv[argv.index("--summaries") + 1]) if "--summaries" in argv else None
        return counts(argv[1], summaries)
    if argv and argv[0] == "diff":
        parsed = parse_diff_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        if parsed[2] != "text":
            reexec_into_venv(argv)
        return diff(*parsed)
    if argv == ["setup"]:
        return setup()
    if argv and argv[0] == "sample":
        parsed = parse_sample_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        reexec_into_venv(argv)
        try:
            if "labels" in parsed[1]:
                parsed[1]["labels"] = load_labels(parsed[1]["labels"])
        except (OSError, ValueError) as problem:
            print(f"test-integrity: cannot read the labels: {problem}", file=sys.stderr)
            return 2
        return sample(parsed[0], **parsed[1])
    if len(argv) == 2 and argv[0] == "fence":
        return fence_file(argv[1])
    if argv and argv[0] == "approval":
        parsed = parse_approval_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_approval(*parsed)
    if argv and argv[0] == "merge-group-pr":
        parsed = parse_merge_group_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_merge_group_pr(*parsed)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
