import datetime
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import ledger

UTC = datetime.timezone.utc
JUNIT = """<testsuites><testsuite name="langspan::store">
<testcase classname="langspan::store" name="steady"/>
<testcase classname="langspan::store" name="retried"><flakyFailure message="try 1"/></testcase>
<testcase classname="langspan::store" name="broken"><flakyFailure/><failure/></testcase>
</testsuite></testsuites>
"""


class Ledger(unittest.TestCase):
    def setUp(self):
        self._dir = tempfile.TemporaryDirectory(prefix="ls-ledger-")
        self.addCleanup(self._dir.cleanup)
        self.root = Path(self._dir.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
        self.git("init", "-q", "-b", "trunk")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.org")

    def git(self, *args, at=None):
        env = dict(self.env)
        if at:
            env.update(GIT_AUTHOR_DATE=at, GIT_COMMITTER_DATE=at)
        return subprocess.run(["git", *args], cwd=self.repo, env=env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, message, at):
        (self.repo / "f").write_text(message)
        self.git("add", "f")
        self.git("commit", "-q", "-m", message, at=at)
        return self.git("rev-parse", "HEAD")

    def run_ledger(self, *args):
        cwd = os.getcwd()
        os.chdir(self.repo)
        try:
            return ledger.main(["--rev", "trunk", *args])
        finally:
            os.chdir(cwd)

    def test_counts_reverts_within_a_week_flakes_and_infra_reruns_apart(self):
        old = self.commit("feat: old", "2026-12-01T00:00:00Z")
        recent = self.commit("feat: recent", "2026-12-08T12:00:00Z")
        self.commit(f'Revert "feat: recent"\n\nThis reverts commit {recent}.', "2026-12-09T01:00:00Z")
        self.commit(f'Revert "feat: old"\n\nThis reverts commit {old}.', "2026-12-09T02:00:00Z")
        self.commit("fix: plain", "2026-12-09T03:00:00Z")
        junit = self.root / "junit" / "1" / "junit-linux-2"
        junit.mkdir(parents=True)
        (junit / "junit.xml").write_text(JUNIT)
        runs = self.root / "runs.json"
        runs.write_text(json.dumps([{"workflow_runs": [
            {"id": 7, "head_sha": "a" * 40, "run_attempt": 2, "conclusion": "success",
             "created_at": "2026-12-09T04:00:00Z"},
            {"id": 8, "head_sha": "b" * 40, "run_attempt": 2, "conclusion": "failure",
             "created_at": "2026-12-09T04:00:00Z"},
            {"id": 9, "head_sha": "c" * 40, "run_attempt": 1, "conclusion": "success",
             "created_at": "2026-12-09T04:00:00Z"},
            {"id": 6, "head_sha": "d" * 40, "run_attempt": 3, "conclusion": "success",
             "created_at": "2026-12-07T04:00:00Z"},
        ]}]))
        issues = self.root / "issues.json"
        issues.write_text(json.dumps([{"number": 1391, "state": "CLOSED", "createdAt": "2026-12-09T05:00:00Z"},
                                      {"number": 1300, "state": "CLOSED", "createdAt": "2026-12-01T05:00:00Z"}]))
        out = self.root / "ledger.json"
        rc = self.run_ledger("--since", "2026-12-09T00:00:00Z", "--until", "2026-12-10T00:00:00Z",
                             "--junit", str(self.root / "junit"), "--runs", str(runs),
                             "--issues", str(issues), "--out", str(out))
        self.assertEqual(rc, 0)
        data = json.loads(out.read_text())
        self.assertEqual(data["landed"], 3)
        self.assertEqual([(r["reverted"], r["within_7d"]) for r in data["reverts"]],
                         [(old, False), (recent, True)])
        self.assertEqual(data["reverts_within_7d"], 1)
        self.assertEqual(data["revert_rate"], round(1 / 3, 4))
        self.assertEqual(data["junit_reports"], 1)
        self.assertEqual([r["test"] for r in data["flaky"]], ["langspan::store retried"])
        self.assertEqual(data["infra_reruns"], [{"run": 7, "sha": "a" * 40, "passed_on_attempt": 2}])
        self.assertEqual(data["trunk_red"], [{"number": 1391, "state": "CLOSED"}])

    def test_counts_owner_fix_ups_by_their_trailer_within_a_week_of_the_landing(self):
        old = self.commit("feat: old", "2026-12-01T00:00:00Z")
        recent = self.commit("feat: recent", "2026-12-08T12:00:00Z")
        self.commit(f"fix: recent's edge\n\nFixes-landed: {recent}", "2026-12-09T01:00:00Z")
        self.commit(f"fix: old's edge\n\nFixes-landed: {old[:12]}", "2026-12-09T02:00:00Z")
        self.commit(f"docs: mention it\n\nSee Fixes-landed: {recent} in prose", "2026-12-09T03:00:00Z")
        out = self.root / "ledger.json"
        self.assertEqual(self.run_ledger("--since", "2026-12-09T00:00:00Z", "--until", "2026-12-10T00:00:00Z",
                                         "--out", str(out)), 0)
        data = json.loads(out.read_text())
        self.assertEqual([(r["fixed"], r["within_7d"]) for r in data["fixups"]],
                         [(old[:12], False), (recent, True)])
        self.assertEqual((data["fixups_within_7d"], data["reverts_within_7d"], data["revert_rate"]), (1, 0, 0.0))

    def test_an_empty_window_has_no_rate_and_an_unreadable_input_exits_two(self):
        self.commit("feat: before", "2026-12-01T00:00:00Z")
        out = self.root / "ledger.json"
        self.assertEqual(self.run_ledger("--since", "2026-12-09T00:00:00Z", "--until", "2026-12-10T00:00:00Z",
                                         "--out", str(out)), 0)
        data = json.loads(out.read_text())
        self.assertEqual((data["landed"], data["revert_rate"], data["flaky"]), (0, None, []))
        self.assertEqual(self.run_ledger("--since", "2026-12-09T00:00:00Z", "--runs",
                                         str(self.root / "missing.json")), 2)


if __name__ == "__main__":
    unittest.main()
