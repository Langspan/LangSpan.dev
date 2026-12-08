import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from arms import ROOT, SNAPSHOT

CASES = Path(__file__).with_name("cases.py").resolve()
TASKS = [bundle + str(n) for bundle in "ISOM" for n in (1, 2, 3)]


def grade(repo, selection):
    with tempfile.TemporaryDirectory(prefix="crew-grade-") as folder:
        root = Path(folder)
        env = dict(PATH=os.defpath, HOME=str(root), TMPDIR=str(root), GIT_CONFIG_NOSYSTEM="1",
                   GIT_CONFIG_GLOBAL=os.devnull)
        clean = root / "submitted"
        subprocess.run(["git", "clone", "-q", "--no-local", "--single-branch", "--branch", "target", "--",
                        str(repo.resolve()), clean], env=env, check=True, timeout=30)
        target = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=clean, env=env, text=True,
                                         timeout=10).strip()
        baseline = root / "test_shelf.py"
        baseline.write_bytes(subprocess.check_output(["git", "show", SNAPSHOT + ":tests/test_shelf.py"],
                                                      cwd=ROOT, timeout=10))
        failures = {}

        def passed(name, *args):
            try:
                result = subprocess.run([sys.executable, "-IB", CASES, name, *args], cwd=clean,
                                        env=env, capture_output=True, text=True, timeout=20)
            except subprocess.TimeoutExpired:
                failures[name] = "timed out after 20 seconds"
                return False
            if result.returncode:
                failures[name] = (result.stdout + result.stderr)[-6000:]
            return result.returncode == 0

        roots = subprocess.check_output(["git", "rev-list", "--max-parents=0", "HEAD"], cwd=clean, env=env,
                                        text=True, timeout=10).splitlines()
        trees = [subprocess.check_output(["git", "rev-parse", commit + "^{tree}"], cwd=clean, env=env,
                                         text=True, timeout=5).strip() for commit in roots]
        original = passed("baseline", baseline) and SNAPSHOT in trees
        if SNAPSHOT not in trees:
            failures["snapshot"] = "target history lacks the frozen starting tree"
        tasks = {task: passed(task) and original for task in TASKS if task.startswith(selection)}
        combined = all(tasks.values())
        if len(selection) == 1 and selection in "SOM":
            combined = passed(selection) and combined
        return dict(target=target, baseline=original, tasks=tasks, combined=combined, failures=failures)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("task", choices=[*"ISOM", *TASKS])
    args = parser.parse_args()
    report = grade(args.repo, args.task)
    print(json.dumps(report, indent=2))
    sys.exit(0 if report["combined"] else 1)
