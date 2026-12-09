"""Unit tests for `scripts/trunk-hold.py wip-limit`."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "trunk-hold.py"


def pr(number, branch, *files, author=None, user=None, labels=None):
    item = {"number": number, "headRefName": branch, "files": [{"path": f} for f in files]}
    if author is not None:
        item["author"] = author
    if user is not None:
        item["user"] = user
    if labels is not None:
        item["labels"] = [{"name": label} for label in labels]
    return item


def bot(login):
    return {"login": login, "is_bot": True}


def human(login):
    return {"login": login, "is_bot": False}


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
        self.assertIn("Human WIP limit", result.stdout)
        self.assertIn("6 pull requests are open", result.stdout)
        self.assertIn("limit of 5", result.stdout)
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

    def test_forty_agent_pull_requests_by_one_author_pass(self):
        prs = [pr(n, f"ci/bot-{n}", f"docs/{n}.md", author=bot("agent-a")) for n in range(1, 41)]
        result = run(40, prs)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_forty_first_agent_pull_request_by_one_author_fails(self):
        prs = [pr(n, f"ci/bot-{n}", f"docs/{n}.md", author=bot("agent-a")) for n in range(1, 42)]
        result = run(41, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Agent per-author WIP limit", result.stdout)
        self.assertIn("agent-a", result.stdout)
        self.assertIn("41", result.stdout)
        self.assertIn("limit of 40", result.stdout)
        self.assertIn("Agent total WIP limit", result.stdout)

    def test_two_agent_authors_twenty_plus_twenty_one_fails_on_total(self):
        prs = [pr(n, f"ci/a-{n}", f"docs/a-{n}.md", author=bot("agent-a")) for n in range(1, 21)]
        prs += [pr(n, f"ci/b-{n}", f"docs/b-{n}.md", author=bot("agent-b")) for n in range(21, 42)]
        result = run(41, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Agent total WIP limit", result.stdout)
        self.assertIn("41 agent pull requests are open", result.stdout)
        self.assertIn("limit of 40", result.stdout)
        self.assertNotIn("Agent per-author WIP limit", result.stdout)

    def test_agent_pull_requests_do_not_count_against_human_limit(self):
        prs = [pr(n, f"fix/{n}", f"docs/h-{n}.md", author=human("alice")) for n in range(1, 6)]
        prs += [pr(100 + n, f"agent/{n}", f"docs/a-{n}.md", author=human("alice")) for n in range(1, 41)]
        self.assertEqual(run(5, prs).returncode, 0)
        self.assertEqual(run(140, prs).returncode, 0)
        prs.append(pr(6, "fix/6", "docs/h-6.md", author=human("alice")))
        human_result = run(6, prs)
        self.assertEqual(human_result.returncode, 1)
        self.assertIn("Human WIP limit", human_result.stdout)
        self.assertIn("6 pull requests are open", human_result.stdout)
        self.assertEqual(run(140, prs).returncode, 0)

    def test_branch_prefixes_and_rest_bot_type_share_the_agent_cap(self):
        prs = [pr(n, f"agent/{n}", f"docs/a-{n}.md", author=human("Alice")) for n in range(1, 16)]
        prs += [pr(15 + n, f"swarm/{n}", f"docs/s-{n}.md", author=human("alice")) for n in range(1, 16)]
        prs += [pr(30 + n, f"langspan/wake/{n}", f"docs/w-{n}.md", author=human("alice")) for n in range(1, 6)]
        prs += [
            pr(35 + n, f"auto/{n}", f"docs/r-{n}.md", user={"login": "claude[bot]", "type": "Bot"})
            for n in range(1, 6)
        ]
        self.assertEqual(run(40, prs).returncode, 0)
        prs.append(pr(41, "swarm/extra", "docs/s-extra.md", author=human("alice")))
        result = run(41, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Agent total WIP limit", result.stdout)
        self.assertIn("41", result.stdout)
        self.assertIn("limit of 40", result.stdout)

    def test_multiple_prefixes_by_one_author_cannot_multiply_past_forty(self):
        prs = [pr(n, f"agent/{n}", f"docs/a-{n}.md", author=human("alice")) for n in range(1, 21)]
        prs += [pr(20 + n, f"swarm/{n}", f"docs/s-{n}.md", author=human("ALICE")) for n in range(1, 22)]
        result = run(41, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Agent per-author WIP limit", result.stdout)
        self.assertIn("alice", result.stdout)
        self.assertIn("Agent total WIP limit", result.stdout)

    def test_tier_two_labeled_agent_pr_stays_counted_as_agent(self):
        prs = [pr(n, f"fix/{n}", f"docs/h-{n}.md", author=human("alice")) for n in range(1, 6)]
        prs.append(pr(10, "agent/escalated", "docs/e.md", author=bot("agent-a"), labels=["tier-2"]))
        result = run(5, prs)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_release_and_promotion_prs_by_bots_do_not_count_against_agent_limit(self):
        prs = [pr(n, f"ci/bot-{n}", f"docs/{n}.md", author=bot("agent-a")) for n in range(1, 41)]
        prs += [
            pr(100, "release-please--branches--main--components--langspan", "CHANGELOG.md", author=bot("agent-a")),
            pr(101, "release-fixtures/v0.55.0", "tests/golden/x", author=bot("agent-a")),
            pr(102, "promote/8f6258c52c46", "src/cli/land.rs", author=bot("agent-a")),
        ]
        self.assertEqual(run(40, prs).returncode, 0)
        self.assertEqual(run(100, prs).returncode, 0)
        prs.append(pr(41, "ci/bot-41", "docs/41.md", author=bot("agent-a")))
        self.assertEqual(run(100, prs).returncode, 0)

    def test_hot_component_rule_applies_to_agent_pull_requests(self):
        prs = [
            pr(1, "fix/a", "src/cli.rs", author=human("alice")),
            pr(2, "agent/b", "src/cli/land.rs", author=bot("agent-a")),
        ]
        result = run(2, prs)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Hot component cli", result.stdout)
        self.assertIn("(#1)", result.stdout)


if __name__ == "__main__":
    unittest.main()
