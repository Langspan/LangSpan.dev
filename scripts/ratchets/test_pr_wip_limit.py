"""Unit tests for `scripts/trunk-hold.py wip-limit`."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "trunk-hold.py"


def pr(number, branch, *files):
    return {"number": number, "headRefName": branch, "files": [{"path": f} for f in files]}


def run(current, prs):
    return subprocess.run(
        [sys.executable, "-I", "-B", str(SCRIPT), "wip-limit", "--pr", str(current), "--open-json", "-"],
        input=json.dumps(prs), capture_output=True, text=True, check=False,
    )


class PrWipLimit(unittest.TestCase):
    def test_five_open_pull_requests_on_separate_components_pass(self):
        prs = [pr(n, f"fix/{n}", f"docs/{n}.md") for n in range(1, 6)]
        result = run(5, prs)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_sixth_open_pull_request_fails_in_one_line(self):
        prs = [pr(n, f"fix/{n}", f"docs/{n}.md") for n in range(1, 7)]
        result = run(6, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("6 pull requests are open", result.stdout)
        self.assertLessEqual(len(result.stdout.strip().splitlines()), 2)

    def test_release_and_promotion_pull_requests_do_not_count(self):
        prs = [pr(n, f"fix/{n}", f"docs/{n}.md") for n in range(1, 6)]
        prs += [
            pr(10, "release-please--branches--main--components--langspan", "CHANGELOG.md"),
            pr(11, "release-fixtures/v0.54.0", "tests/golden/x"),
            pr(12, "promote/8f6258c52c46", "src/cli/land.rs"),
        ]
        result = run(5, prs)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_two_open_pull_requests_on_one_hot_component_fail_naming_the_other(self):
        prs = [pr(1, "fix/a", "src/briefing/output.rs"), pr(2, "fix/b", "src/briefing.rs")]
        result = run(2, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Hot component briefing", result.stdout)
        self.assertIn("(#1)", result.stdout)
        self.assertIn("another on src/briefing.", result.stdout)

    def test_each_hot_component_is_its_module_and_its_folder(self):
        for component in ["protocol", "briefing", "install", "cli", "graph"]:
            prs = [pr(1, "fix/a", f"src/{component}.rs"), pr(2, "fix/b", f"src/{component}/x.rs")]
            self.assertEqual(run(2, prs).returncode, 1, component)

    def test_other_modules_and_lookalike_names_are_not_hot(self):
        prs = [
            pr(1, "fix/a", "src/swarm.rs", "src/cli_helpers.rs", "docs/cli.md"),
            pr(2, "fix/b", "src/swarm/stop.rs", "src/cli_helpers.rs", "docs/cli.md"),
        ]
        result = run(2, prs)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
