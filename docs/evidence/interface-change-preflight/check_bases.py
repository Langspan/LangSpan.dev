"""Run each frozen Django utility suite on its unmodified base before agent trials."""

import argparse
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

from verify_inputs import PROTOCOL


def check(repo, base, target, tree):
    archive = subprocess.check_output(["git", "-C", repo, "archive", base])
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(tree, filter="data")
    env = dict(os.environ, PYTHONPATH=str(tree), PYTHONDONTWRITEBYTECODE="1")
    result = subprocess.run(
        [sys.executable, "tests/runtests.py", "--parallel=1", "--verbosity=1", target],
        cwd=tree, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    # A zero exit with zero discovered tests cannot validate the frozen target.
    ran = re.search(r"^Ran (\d+) tests? in ", result.stdout, re.MULTILINE)
    count = int(ran.group(1)) if ran else None
    passed = result.returncode == 0 and bool(count)
    if not passed:
        print(result.stdout, file=sys.stderr)
    return {"base": base, "suite": target, "exit": result.returncode, "tests": count,
            "passed": passed}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("django_git", help="Git repository containing all 12 frozen base commits")
    parser.add_argument("--suite", help="check only bases assigned this exact suite")
    args = parser.parse_args()
    checked = 0
    passed = True
    for line in PROTOCOL.read_text().splitlines():
        if re.match(r"^\| \d+ \|", line):
            _, _, _, _, base, target, _ = re.findall(r"`([^`]+)`", line)
            if args.suite and args.suite != target:
                continue
            checked += 1
            with tempfile.TemporaryDirectory() as tree:
                row = check(args.django_git, base, target, tree)
            print(json.dumps(row), flush=True)
            passed = passed and row["passed"]
    sys.exit(0 if checked and passed else 1)
