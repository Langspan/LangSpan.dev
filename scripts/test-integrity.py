#!/usr/bin/env python3
"""Check that a green test result is real.

  test-integrity.py counts FILE
      Read the saved output of cargo nextest or cargo test and fail when no
      test ran, a test failed, or no summary line is present. A run that
      selected nothing is inconclusive, not green.

  test-integrity.py diff [--base REV]
      List what the change from REV (default origin/main) to the working
      tree does to the checks: removed test functions, removed assertions,
      new #[ignore] markers, deleted or renamed test files, changed golden
      files and changed CI workflows. Exit 1 when anything is listed, so each
      item gets a stated reason in the pull request. It reports; it judges
      nothing.
"""

import re
import subprocess
import sys

NEXTEST = re.compile(r"Summary \[.*?\]\s+(\d+) tests? run: (\d+) passed(?:.*?(\d+) failed)?(?:.*?(\d+) skipped)?")
CARGO = re.compile(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored")
TEST_PATH = re.compile(r"^(tests/|crates/[^/]+/tests/|src/.*tests?\.rs$|fuzz/)")
GOLDEN = re.compile(r"^tests/golden/")
WORKFLOW = re.compile(r"^\.github/workflows/")
ASSERT = re.compile(r"\b(assert(_eq|_ne)?!|prop_assert(_eq|_ne)?!|expect\(|should_panic)")


def counts(path):
    text = open(path, encoding="utf-8", errors="replace").read()
    run = passed = failed = 0
    found = False
    for m in NEXTEST.finditer(text):
        found = True
        run += int(m.group(1))
        passed += int(m.group(2))
        failed += int(m.group(3) or 0)
    for m in CARGO.finditer(text):
        found = True
        run += int(m.group(1)) + int(m.group(2))
        passed += int(m.group(1))
        failed += int(m.group(2))
    if not found:
        print("test-integrity: inconclusive: no test summary in the output")
        return 1
    print(f"test-integrity: {run} run, {passed} passed, {failed} failed")
    if run == 0:
        print("test-integrity: inconclusive: no test ran")
        return 1
    return 1 if failed else 0


def git(*args):
    return subprocess.run(["git", "--no-optional-locks", *args], capture_output=True,
                          text=True, check=True).stdout


def diff(base):
    findings = []
    for line in git("diff", "--name-status", "-M", base).splitlines():
        status, *paths = line.split("\t")
        path = paths[-1]
        if status.startswith("D") and TEST_PATH.search(paths[0]):
            findings.append(f"deleted test file: {paths[0]}")
        elif status.startswith("R") and TEST_PATH.search(paths[0]):
            findings.append(f"renamed test file: {paths[0]} -> {path}")
        if GOLDEN.search(path) and not status.startswith("A"):
            findings.append(f"changed golden file: {path}")
        if WORKFLOW.search(path):
            findings.append(f"changed CI workflow: {path}")
    current = None
    for line in git("diff", "-U0", base, "--", "*.rs").splitlines():
        if line.startswith("+++ "):
            current = line[6:] if line.startswith("+++ b/") else None
            continue
        if not current or line.startswith("---"):
            continue
        if line.startswith("-") and re.search(r"#\[(test|tokio::test)\]|^\-\s*fn \w+\(\)|proptest!", line):
            if TEST_PATH.search(current) or "#[test]" in line:
                findings.append(f"removed test code in {current}: {line[1:].strip()[:80]}")
        elif line.startswith("-") and ASSERT.search(line):
            findings.append(f"removed assertion in {current}: {line[1:].strip()[:80]}")
        elif line.startswith("+") and "#[ignore" in line:
            findings.append(f"new #[ignore] in {current}")
    for f in findings:
        print(f"test-integrity: {f}")
    if not findings:
        print(f"test-integrity: no test, assertion, golden file or workflow removed or weakened since {base}")
    return 1 if findings else 0


def main(argv):
    if len(argv) == 2 and argv[0] == "counts":
        return counts(argv[1])
    if argv and argv[0] == "diff":
        base = argv[argv.index("--base") + 1] if "--base" in argv else "origin/main"
        return diff(base)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
