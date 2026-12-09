"""Give each CI test shard an even share of the measured test time (#486).

nextest's own partitions (hash, count, slice) split by name or position and
ignore how long a test takes, so one shard could get several of the slowest
tests. This script assigns them from the times in scripts/ci-test-times.tsv
and prints a nextest filterset for one shard.

  record --platform P JUNIT...  Replace platform P's rows of the times file
                                with the times in full runs' JUnit reports
                                (one per shard); a test in several runs gets
                                its mean. Record from runs with the
                                benchmark dry runs on.
  assign [--platform P] --shard K/N LIST_JSON
                                Print shard K's expected test count, then its
                                filterset, for `cargo nextest list
                                --message-format json` output LIST_JSON.
                                The platform defaults to this machine's.
  count LIST_JSON               Print how many tests LIST_JSON selects.
  balance [--platform P] --shards N
                                Print each shard's expected seconds, from the
                                times file alone.
  select --event E [--root DIR] (--from A --to B | --paths-file F | PATH...)
                                Print which tests a change needs. Only a pull
                                request that touches test targets alone
                                narrows: to those targets, every target that
                                reads the test tree, and ratchets. Anything
                                else runs the full suite.

A unit is one test the times file names, or the rest of a binary's tests.
Units go longest first to the shard that would then finish first; ties go
to the lower shard, so every shard computes the same assignment. Each listed
test is in exactly one unit, so the shards together run every test once.
A test or binary the file doesn't name still runs: it goes with the rest of
its binary, or as a binary of its own weighed at the platform's mean time
of the tests not named singly.

Options: --times FILE (default scripts/ci-test-times.tsv); --skip-dry-runs,
when LANGSPAN_BENCH_DRY_RUNS=skip makes the benchmark dry runs return at
once; --threads N, the tests one shard runs at once (default: the
platform's on CI's standard runners, 4 on Linux and 3 on macOS, never this
machine's, so every shard of a platform computes the same assignment
whatever runner it lands on).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

TIMES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ci-test-times.tsv")
PLATFORMS = ("linux", "macos")
# The threads of CI's standard runners (ubuntu-24.04, macos-26).
THREADS = {"linux": 4, "macos": 3}
# A test that took this long on its platform gets a row of its own.
SINGLE_SECONDS = 2.0
REST = "*"
DRY_RUN_BINARY = "langspan::benchmark_harness"
DRY_RUN_PREFIX = "dry_run_"
MAX_TIMES_BYTES = 1 << 20
MAX_JUNIT_BYTES = 32 << 20
MAX_LIST_BYTES = 64 << 20
# Every name goes into a filterset unquoted, so it may not hold a character
# the filterset grammar reads (a parenthesis, comma, slash-delimited regex).
NAME = re.compile(r"^[A-Za-z0-9_:./-]+$")
HEADER = """\
# Measured test time per CI platform, read by scripts/ci-shards.py to
# balance the full lane's shards. Columns: platform, nextest binary id,
# test name (* for the binary's other tests), seconds, tests. Rewrite a
# platform's rows from full runs' JUnit reports, dry runs on (a test in
# several runs gets its mean):
#   python3 -I -B scripts/ci-shards.py record --platform linux run-*/junit-linux-*/junit.xml
"""

SELECTABLE_EVENTS = frozenset({"pull_request"})
FALLBACK_EXACT = frozenset(
    {
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "build.rs",
        "deny.toml",
        "release-please-config.json",
        ".release-please-manifest.json",
    }
)
FALLBACK_BASENAMES = frozenset({"Cargo.toml", "Cargo.lock", "build.rs"})
FALLBACK_PREFIXES = (
    ".cargo/",
    ".config/",
    ".github/",
    "scripts/",
    ".langspan/",
    "crates/langspan-core/",
    "crates/langspan-graph/src/",
    "crates/langspan-windows/",
    "src/",
    "tests/support/",
    "tests/common/",
    "tests/fixtures/",
    "tests/golden/",
    "tests/live/",
    "crates/langspan-graph/tests/support/",
    "crates/langspan-graph/tests/common/",
    "fixtures/",
    "benchmarks/",
    "clients/",
    "packaging/",
    "fuzz/",
)
READS_TESTS = re.compile(r'tests/|"tests"|ls-files|read_dir|WalkDir|walkdir')
ROOT_TEST_FILE = re.compile(r"^tests/([A-Za-z0-9_]+)\.rs$")
ROOT_TEST_SUBMODULE = re.compile(r"^tests/([A-Za-z0-9_]+)/.+\.rs$")
GRAPH_TEST_FILE = re.compile(r"^crates/langspan-graph/tests/([A-Za-z0-9_]+)\.rs$")
CONTROL_CHARS = re.compile(r"[\r\n\t\x00-\x1f\x7f`]+")


class Refused(Exception):
    pass


def read_bounded(path, limit):
    try:
        size = os.path.getsize(path)
    except OSError as e:
        raise Refused(f"can't read {path}: {e.strerror}")
    if size > limit:
        raise Refused(f"{path} is {size} bytes, over the {limit}-byte bound")
    with open(path, "rb") as f:
        return f.read(limit + 1)


def checked(name, what):
    if not NAME.match(name):
        raise Refused(f"the {what} {name!r} has a character a nextest filterset can't hold unquoted")
    return name


def read_times(path, platform=None):
    """{platform: {binary: {test or REST: (seconds, tests)}}}, or one
    platform's part, which must not be empty."""
    times = {p: {} for p in PLATFORMS}
    if platform is None and not os.path.exists(path):
        return times
    text = read_bounded(path, MAX_TIMES_BYTES).decode("utf-8")
    for number, line in enumerate(text.splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        try:
            on, binary, test, seconds, tests = fields
            row = (float(seconds), int(tests))
        except ValueError:
            raise Refused(f"{path}:{number}: expected platform, binary, test, seconds and tests separated by tabs")
        if on not in times:
            raise Refused(f"{path}:{number}: unknown platform {on!r}; expected one of {', '.join(PLATFORMS)}")
        times[on].setdefault(binary, {})[test] = row
    if platform is None:
        return times
    if not times[platform]:
        raise Refused(f"{path} has no {platform} times; record them from a full run's JUnit reports (see its header)")
    return times[platform]


def record(args):
    times = read_times(args.times)
    # Each test's times over every report, so several runs' reports give
    # each test its mean.
    seen = {}
    for path in args.junit:
        root = ET.fromstring(read_bounded(path, MAX_JUNIT_BYTES))
        for suite in root.iter("testsuite"):
            binary = checked(suite.get("name", ""), "binary id")
            for case in suite.iter("testcase"):
                test = checked(case.get("name", ""), "test name")
                seen.setdefault(binary, {}).setdefault(test, []).append(float(case.get("time", "0")))
    if not seen:
        raise Refused("the JUnit reports hold no tests")
    binaries = {}
    for binary, tests in seen.items():
        rows = binaries[binary] = {}
        for test, runs in tests.items():
            seconds = sum(runs) / len(runs)
            # To the millisecond JUnit gives, so a mean isn't split by float error.
            if round(seconds, 3) >= SINGLE_SECONDS:
                rows[test] = (seconds, 1)
            else:
                total, count = rows.get(REST, (0.0, 0))
                rows[REST] = (total + seconds, count + 1)
    times[args.platform] = binaries
    lines = [HEADER]
    for platform in PLATFORMS:
        for binary in sorted(times[platform]):
            for test, (seconds, tests) in sorted(times[platform][binary].items()):
                lines.append(f"{platform}\t{binary}\t{test}\t{seconds:.1f}\t{tests}\n")
    with open(args.times, "w", encoding="utf-8") as f:
        f.writelines(lines)


def listed(path):
    """{binary: [test, ...]}, the tests nextest would run, from its list JSON."""
    try:
        suites = json.loads(read_bounded(path, MAX_LIST_BYTES))["rust-suites"]
        tests = {}
        for binary, suite in suites.items():
            names = [t for t, case in suite["testcases"].items() if case["filter-match"]["status"] == "matches"]
            if names:
                tests[checked(binary, "binary id")] = sorted(checked(t, "test name") for t in names)
        return tests
    except (ValueError, KeyError, TypeError, AttributeError) as e:
        raise Refused(f"{path} is not `cargo nextest list --message-format json` output: {e!r}")


def weigh(rows, test, skip_dry_runs, binary):
    if skip_dry_runs and binary == DRY_RUN_BINARY and test.startswith(DRY_RUN_PREFIX):
        return 0.0
    return rows[test][0]


def units_of(times, tests, skip_dry_runs):
    """[(seconds, longest single test, filterset, tests)] covering every listed test once."""
    rests = [row for rows in times.values() for name, row in rows.items() if name == REST]
    mean = sum(s for s, _ in rests) / max(1, sum(n for _, n in rests))
    units = []
    for binary, names in tests.items():
        rows = times.get(binary, {})
        single = [t for t in names if t != REST and t in rows]
        for test in single:
            seconds = weigh(rows, test, skip_dry_runs, binary)
            units.append((seconds, seconds, f"(binary_id(={binary}) & test(={test}))", 1))
        rest = len(names) - len(single)
        if not rest:
            continue
        total, recorded = rows.get(REST, (mean * rest, rest))
        seconds = total * rest / max(1, recorded)
        if single:
            others = " | ".join(f"test(={t})" for t in single)
            expr = f"(binary_id(={binary}) & not ({others}))"
        else:
            expr = f"binary_id(={binary})"
        units.append((seconds, seconds / rest, expr, rest))
    return units


def assign(units, shards, threads):
    """Longest first, each to the shard that would then finish first, or of
    those the one with the least work (an empty shard before a full one)."""
    loads = [{"work": 0.0, "longest": 0.0, "units": []} for _ in range(shards)]

    def finish(load, unit):
        return max((load["work"] + unit[0]) / threads, load["longest"], unit[1])

    for unit in sorted(units, key=lambda u: (-u[0], u[2])):
        best = min(range(shards), key=lambda k: (finish(loads[k], unit), loads[k]["work"], k))
        load = loads[best]
        load["work"] += unit[0]
        load["longest"] = max(load["longest"], unit[1])
        load["units"].append(unit)
    for load in loads:
        load["seconds"] = max(load["work"] / threads, load["longest"])
    return loads


def shard_spec(text):
    match = re.fullmatch(r"([1-9][0-9]*)/([1-9][0-9]*)", text)
    if not match or int(match.group(1)) > int(match.group(2)):
        raise Refused(f"--shard is {text!r}; expected K/N with 1 <= K <= N")
    return int(match.group(1)), int(match.group(2))


def sanitize_reason(text):
    return CONTROL_CHARS.sub(" ", text).strip()[:240]


def full_selection(reason):
    return {
        "mode": "full",
        "targets": [],
        "cargo_args": [],
        "filter": "",
        "reason": sanitize_reason(reason),
    }


def normalize_relpath(raw):
    path = raw.strip()
    while path.startswith("./"):
        path = path[2:]
    if not path or path.startswith("/") or "\\" in path or CONTROL_CHARS.search(path):
        return None
    if ".." in path.split("/"):
        return None
    return path


def readers_of_tests(root):
    """Return the root test targets whose source (or own submodules) may read
    test files or walk the repository: a deliberate superset."""
    readers = set()
    tests_dir = os.path.join(root, "tests")
    for entry in sorted(os.listdir(tests_dir)):
        match = ROOT_TEST_FILE.fullmatch(f"tests/{entry}")
        if not match:
            continue
        name = match.group(1)
        sources = [os.path.join(tests_dir, entry)]
        sub = os.path.join(tests_dir, name)
        for dirpath, _, files in os.walk(sub):
            sources.extend(os.path.join(dirpath, f) for f in files if f.endswith(".rs"))
        for source in sources:
            with open(source, encoding="utf-8", errors="replace") as handle:
                if READS_TESTS.search(handle.read()):
                    readers.add(("langspan", name))
                    break
    return readers


def select_paths(event, paths, root=None):
    """Return impacted target selection for a diff path list with strict PR/MQ parity.

    Only a pull request may narrow, and only for a diff that touches test
    targets alone: it runs those targets, every target that reads the test
    tree (readers_of_tests) and ratchets. A merge group, push, schedule or
    manual run, a diff with any other path (Markdown included), a deleted or
    unmapped path, or a missing root runs the full suite.
    """
    if event not in SELECTABLE_EVENTS:
        label = sanitize_reason(event or "unknown")
        return full_selection(f"full: event '{label}' always runs the full suite")
    if not paths:
        return full_selection("full: no changed paths resolved; falling back to the full suite")
    if root is None:
        return full_selection("full: no repository root to find the targets that read tests")

    selected = set()
    for raw in paths:
        path = normalize_relpath(raw)
        if path is None:
            return full_selection(f"full: invalid or unsafe path '{sanitize_reason(raw)}' requires the full suite")
        if (
            path in FALLBACK_EXACT
            or os.path.basename(path) in FALLBACK_BASENAMES
            or path.startswith(FALLBACK_PREFIXES)
        ):
            return full_selection(f"full: fallback path '{path}' requires the full suite")

        root_test = ROOT_TEST_FILE.fullmatch(path)
        if root_test:
            name = root_test.group(1)
            if name == "mod" or not os.path.isfile(os.path.join(root, path)):
                return full_selection(f"full: test path '{path}' cannot be mapped safely; falling back to the full suite")
            selected.add(("langspan", name))
            selected.add(("langspan", "ratchets"))
            continue

        root_sub = ROOT_TEST_SUBMODULE.fullmatch(path)
        if root_sub:
            name = root_sub.group(1)
            if not (
                os.path.isfile(os.path.join(root, f"tests/{name}.rs"))
                and os.path.isfile(os.path.join(root, path))
            ):
                return full_selection(f"full: test submodule '{path}' has no parent test target; falling back to the full suite")
            selected.add(("langspan", name))
            selected.add(("langspan", "ratchets"))
            continue

        graph_test = GRAPH_TEST_FILE.fullmatch(path)
        if graph_test:
            name = graph_test.group(1)
            if name == "mod" or not os.path.isfile(os.path.join(root, path)):
                return full_selection(f"full: graph test path '{path}' cannot be mapped safely; falling back to the full suite")
            selected.add(("langspan-graph", name))
            selected.add(("langspan", "ratchets"))
            continue

        return full_selection(f"full: unmapped path '{path}' requires the full suite")

    if not selected:
        return full_selection("full: no targets mapped; falling back to the full suite")
    try:
        selected |= readers_of_tests(root)
    except OSError:
        return full_selection("full: could not read the test tree; falling back to the full suite")

    ordered = sorted(selected)
    binary_ids = [checked(f"{pkg}::{target}", "binary id") for pkg, target in ordered]
    test_names = sorted({checked(target, "test target") for _, target in ordered})
    cargo_args = ["--bin", "langspan"]
    for name in test_names:
        cargo_args.extend(["--test", name])
    filter_expr = " | ".join(f"binary_id(={bid})" for bid in binary_ids)
    reason = sanitize_reason(f"selected {len(binary_ids)} target(s) for a test-only diff, readers of the test tree included")
    return {
        "mode": "selected",
        "targets": binary_ids,
        "cargo_args": cargo_args,
        "filter": filter_expr,
        "reason": reason,
    }


def select_cmd(args):
    root = args.root
    if args.from_rev is not None or args.to_rev is not None:
        if not args.from_rev or not args.to_rev:
            return full_selection("full: incomplete git diff range; falling back to the full suite")
        try:
            proc = subprocess.run(
                ["git", "--no-optional-locks", "diff", "--no-renames", "--name-only", args.from_rev, args.to_rev],
                cwd=root or ".",
                capture_output=True,
                text=True,
                check=True,
            )
            paths = [line for line in proc.stdout.splitlines() if line.strip()]
        except (OSError, subprocess.CalledProcessError):
            return full_selection("full: git diff failed; falling back to the full suite")
    elif args.paths_file is not None:
        try:
            if args.paths_file == "-":
                text = sys.stdin.read(MAX_LIST_BYTES)
            else:
                text = read_bounded(args.paths_file, MAX_LIST_BYTES).decode("utf-8")
            paths = [line for line in text.splitlines() if line.strip()]
        except (OSError, UnicodeDecodeError, Refused):
            return full_selection("full: could not read changed paths; falling back to the full suite")
    else:
        paths = [p for p in args.paths if p.strip()]
    return select_paths(args.event, paths, root=root)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--times", default=TIMES)
    sub = parser.add_subparsers(dest="command", required=True)
    rec = sub.add_parser("record")
    rec.add_argument("--platform", choices=PLATFORMS, required=True)
    rec.add_argument("junit", nargs="+")
    here = {"linux": "linux", "darwin": "macos"}.get(sys.platform)
    for name in ("assign", "balance"):
        p = sub.add_parser(name)
        p.add_argument("--platform", choices=PLATFORMS, default=here, required=here is None)
        p.add_argument("--skip-dry-runs", action="store_true")
        p.add_argument("--threads", type=int)
    sub.choices["assign"].add_argument("--shard", required=True)
    sub.choices["assign"].add_argument("list")
    sub.choices["balance"].add_argument("--shards", type=int, required=True)
    sub.add_parser("count").add_argument("list")
    sel = sub.add_parser("select")
    sel.add_argument("--event", required=True)
    sel.add_argument("--root", default=None)
    sel.add_argument("--from", dest="from_rev", default=None)
    sel.add_argument("--to", dest="to_rev", default=None)
    sel.add_argument("--paths-file", default=None)
    sel.add_argument("--format", choices=("json", "github"), default="json")
    sel.add_argument("paths", nargs="*")
    args = parser.parse_args()
    if getattr(args, "threads", 0) is None:
        args.threads = THREADS[args.platform]
    try:
        if args.command == "record":
            record(args)
        elif args.command == "count":
            print(sum(len(names) for names in listed(args.list).values()))
        elif args.command == "select":
            result = select_cmd(args)
            if args.format == "github":
                print(f"select_mode={result['mode']}")
                print(f"select_targets={' '.join(result['cargo_args'])}")
                print(f"select_filter={result['filter']}")
                print(f"select_reason={result['reason']}")
            else:
                print(json.dumps(result, sort_keys=True))
        elif args.command == "assign":
            shard, shards = shard_spec(args.shard)
            tests = listed(args.list)
            times = read_times(args.times, args.platform)
            mine = assign(units_of(times, tests, args.skip_dry_runs), shards, max(1, args.threads))[shard - 1]
            print(sum(u[3] for u in mine["units"]))
            print(" | ".join(sorted(u[2] for u in mine["units"])) or "none()")
        else:
            times = read_times(args.times, args.platform)
            units = []
            for binary, rows in times.items():
                for test, (_, n) in rows.items():
                    weight = weigh(rows, test, args.skip_dry_runs, binary)
                    units.append((weight, weight / n, f"{binary} {test}", n))
            for k, load in enumerate(assign(units, max(1, args.shards), max(1, args.threads)), 1):
                print(f"{k}\t{load['seconds']:.1f}")
    except Refused as e:
        print(f"ci-shards.py: {e}", file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
