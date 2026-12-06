import json
import os
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.parse import parse_qs

from render import markdown
from report import collect


class Cohort(unittest.TestCase):
    def test_squash_main_only_commits_two_attempts_and_outstanding_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory)
            env = dict(os.environ, GIT_AUTHOR_NAME="Test", GIT_COMMITTER_NAME="Test",
                       GIT_AUTHOR_EMAIL="a@example.org", GIT_COMMITTER_EMAIL="a@example.org",
                       GIT_AUTHOR_DATE="2001-01-01T00:00:00Z", GIT_COMMITTER_DATE="2001-01-01T00:00:00Z")

            def git(*args, data=""):
                return subprocess.check_output(["git", "-C", directory, *args], input=data,
                                               env=env, text=True).strip()

            git("init", "-q")
            tree = git("mktree")
            base = git("commit-tree", tree, data="base")
            first = git("commit-tree", tree, "-p", base, data="first")
            head = git("commit-tree", tree, "-p", first, data="second")
            squash = git("commit-tree", tree, "-p", base, data="manual squash")
            release = git("commit-tree", tree, "-p", squash, data="release")
            sync = git("commit-tree", tree, "-p", head, "-p", release, data="sync")
            later = git("commit-tree", tree, "-p", sync, data="later")
            git("tag", "v1", release)
            with sqlite3.connect(repo / "state.sqlite3") as db:
                db.execute("CREATE TABLE events (seq INTEGER PRIMARY KEY, recorded_at_ms, event_json)")
                for i, result in enumerate(["check_failed", "landed"]):
                    turn = f"T{i}"
                    events = [(1, dict(type="turn_taken", turn=dict(turn_id=turn))),
                              (6, dict(type="turn_released", turn_id=turn, attempts=[
                                  dict(target_oid=base, commit_oid=head, result=dict(type=result))]))]
                    if result == "landed":
                        events.insert(1, (5, dict(type="landed", landing=dict(landing_id="accepted",
                                      commit_oid=head, tree_oid=tree, check_id="missing"))))
                    for at, event in events:
                        row = event.get("turn", event.get("landing", event))
                        row.update(workspace_id="W", onto="integration")
                        db.execute("INSERT INTO events VALUES(NULL,?,?)", (at + i * 10, json.dumps(event)))

            def api(repository, path, paginate=False):
                if path.startswith("actions/runs?"):
                    query = parse_qs(path.split("?")[1])
                    sha = query["head_sha"][0]
                    workflows = [] if query["event"] != ["push"] else [
                        dict(id=sha, head_sha=sha, head_branch="integration", event="push",
                             created_at="1970-01-01T00:00:00.035Z", path="verify.yml", run_attempt=1)]
                    return [{"workflow_runs": workflows}]
                if "/jobs?" in path:
                    sha = path.split("/")[2]
                    return [dict(jobs=[dict(name="Linux", id=sha, head_sha=sha, run_attempt=1,
                                created_at="1970-01-01T00:00:00.040Z", started_at="1970-01-01T00:00:00.050Z",
                                completed_at="1970-01-01T00:00:00.085Z", conclusion="failure")])]
                if "/reviews?" in path:
                    return [[]]
                if path.startswith("releases/"):
                    return {"published_at": "2001-01-01T05:00:00Z"}
                return dict(base=dict(ref="main"), head=dict(sha=head, ref="candidate"),
                            created_at="2001-01-01T02:00:00Z", merged_at="2001-01-01T04:00:00Z",
                            closed_at="2001-01-01T04:00:00Z", merge_commit_sha=squash)

            config = dict(since="1970-01-01T00:00:00Z", cutoff="2001-01-01T05:01:00Z",
                          base=base, head=later, workspace="W", repository="example/repository",
                          trunk="integration", main="main", workflow="verify.yml", verifier="Linux",
                          promotions=[dict(pr=7, required=["Linux"], mode="manual", release="v1")])
            with patch("hosted.api", api):
                report = collect(config, repo, repo, repo, None)
            self.assertEqual([r["id"] for r in report["changes"]], [first, head, later])
            self.assertEqual(report["outstanding"], 1)
            self.assertEqual(report["by_change"]["author_to_main_ms"],
                             dict(median_ms=14_400_000, known=2, unknown=1))
            self.assertEqual(report["by_change"]["ready_to_queue_ms"]["unknown"], 3)
            self.assertEqual(len(report["landing_attempts"]), 2)
            self.assertEqual(report["changes"][0]["attempts"], ["T0/1", "T1/1"])
            self.assertEqual(report["changes"][0]["push"], 15)
            self.assertEqual(report["promotions"][0]["proof"], "identical tree")
            self.assertEqual(report["changes"][0]["mode"], "manual")
            self.assertIsNotNone(report["changes"][0]["released"])
            self.assertIsNone(report["changes"][0]["eligible"])
            self.assertEqual(report["by_change"]["push_to_dispatch_ms"],
                             dict(median_ms=20, known=2, unknown=1))
            self.assertEqual(report["by_verification_attempt"]["push_to_dispatch_ms"],
                             dict(median_ms=20, known=1, unknown=1))
            self.assertIsNone(report["changes"][-1]["push_to_dispatch_ms"])
            self.assertEqual(report["by_change"]["workflow_creation_to_verdict_ms"],
                             dict(median_ms=50, known=3, unknown=0))
            self.assertIn("workflow creation to Linux verdict (includes failures)", markdown(report))
