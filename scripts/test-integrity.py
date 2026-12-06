#!/usr/bin/env python3
"""Check that a green test result is real.

  test-integrity.py counts FILE [--summaries N]
      Read the saved output of cargo nextest or cargo test. Green means a
      summary is present, at least one test ran, every test that ran passed
      (none failed or timed out), and no line reports an error such as a
      failed build. With --summaries N, the output must hold N summaries,
      one per shard or per test binary, so a missing shard is caught.
      Anything else is inconclusive or failed, never green.

  test-integrity.py diff [--base REV]
      List what the change from the merge base with REV (default
      origin/main) to the working tree does to the checks: removed test
      functions, removed assertions, new ignore markers, deleted or renamed
      test files, changed golden files, and changed CI workflows or test
      selection. Exit 1 when anything is listed, so each item gets a stated
      reason in the pull request. It reports; it judges nothing.
"""

import re
import subprocess
import sys

NEXTEST = re.compile(r"Summary \[[^\]]*\]\s+(\d+) tests? run: (.*)")
CARGO = re.compile(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored")
ERROR = re.compile(r"^error(\[|:)", re.M)
TEST_PATH = re.compile(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$")
GOLDEN = re.compile(r"(^|/)tests/golden/")
SELECTION = re.compile(r"^(\.github/workflows/|\.config/nextest\.toml$|scripts/check\.sh$|scripts/ci-test-times\.tsv$|scripts/ci-changes\.sh$)")
ASSERT = re.compile(r"\b(assert(_eq|_ne|_matches)?!|prop_assert(_eq|_ne)?!|should_panic)")
TEST_ATTR = re.compile(r"#\[(test|tokio::test|rstest)\b|proptest!")
IGNORE = re.compile(r"#\[ignore|cfg_attr\([^)]*ignore")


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
    return subprocess.run(["git", "--no-optional-locks", *args], capture_output=True,
                          text=True, check=True).stdout


def diff(base):
    since = git("merge-base", base, "HEAD").strip()
    findings = []
    for line in git("diff", "--name-status", "-M", since).splitlines():
        status, *paths = line.split("\t")
        path = paths[-1]
        if status.startswith("D") and TEST_PATH.search(paths[0]):
            findings.append(f"deleted test file: {paths[0]}")
        elif status.startswith("R") and TEST_PATH.search(paths[0]):
            findings.append(f"renamed test file: {paths[0]} -> {path}")
        if GOLDEN.search(path) and not status.startswith("A"):
            findings.append(f"changed golden file: {path}")
        if SELECTION.search(path):
            findings.append(f"changed CI or test selection: {path}")
    current = None
    for line in git("diff", "-U0", since, "--", "*.rs").splitlines():
        if line.startswith("--- a/"):
            current = line[6:]
            continue
        if line.startswith("+++ "):
            if line.startswith("+++ b/"):
                current = line[6:]
            continue
        if not current or line.startswith("---"):
            continue
        if line.startswith("-") and TEST_ATTR.search(line):
            findings.append(f"removed test in {current}: {line[1:].strip()[:80]}")
        elif line.startswith("-") and ASSERT.search(line):
            findings.append(f"removed assertion in {current}: {line[1:].strip()[:80]}")
        elif line.startswith("+") and IGNORE.search(line):
            findings.append(f"new ignore marker in {current}")
    for f in findings:
        print(f"test-integrity: {f}")
    if not findings:
        print(f"test-integrity: no test, assertion, golden file or test selection removed or weakened since {since[:10]}")
    return 1 if findings else 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "counts":
        summaries = int(argv[argv.index("--summaries") + 1]) if "--summaries" in argv else None
        return counts(argv[1], summaries)
    if argv and argv[0] == "diff":
        base = argv[argv.index("--base") + 1] if "--base" in argv else "origin/main"
        return diff(base)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
