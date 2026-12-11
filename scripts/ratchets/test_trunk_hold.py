"""Unit tests for `scripts/trunk-hold.py` promotion checks.

    python3 -I -B scripts/ratchets/test_trunk_hold.py
"""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "trunk-hold.py"

FAKE_GH = """#!/usr/bin/env python3
import json
import os
from pathlib import Path
import sys

state = json.loads(Path(os.environ["FAKE_GH_STATE"]).read_text(encoding="utf-8"))
args = sys.argv[1:]
if args[:2] == ["api", "graphql"]:
    print(json.dumps({"data": state["graphql"]}))
    sys.exit(0)
if args[0] == "api":
    endpoint = args[1]
    prefix = "repos/" + os.environ["GH_REPO"] + "/"
    if not endpoint.startswith(prefix):
        sys.stderr.write(f"unexpected repo in endpoint: {endpoint}\\n")
        sys.exit(2)
    path = endpoint[len(prefix):]
    if path in state["api"]:
        print(json.dumps(state["api"][path]))
        sys.exit(0)
    if path.startswith("actions/artifacts?name="):
        print(json.dumps({"total_count": 0, "artifacts": []}))
        sys.exit(0)
    sys.stderr.write(f"unmocked api endpoint: {path}\\n")
    sys.exit(2)
sys.stderr.write(f"unexpected gh args: {args!r}\\n")
sys.exit(2)
"""

PROMOTED_SHA = "a" * 40
OTHER_SHA = "b" * 40
BASE_SHA = "c" * 40


def make_push_api(sha, run_id=42):
    return {
        f"actions/workflows/check.yml/runs?event=push&head_sha={sha}&per_page=2": {
            "total_count": 1,
            "workflow_runs": [{
                "id": run_id,
                "event": "push",
                "head_sha": sha,
                "head_branch": "trunk",
                "run_attempt": 1,
                "path": ".github/workflows/check.yml",
                "head_repository": {"full_name": "acme/shop"},
                "status": "completed",
                "conclusion": "success",
            }],
        },
        f"actions/runs/{run_id}/attempts/1/jobs?per_page=100": {
            "total_count": 1,
            "jobs": [{
                "name": "Linux",
                "run_id": run_id,
                "head_sha": sha,
                "status": "completed",
                "conclusion": "success",
            }],
        },
    }


def make_macos_postmerge(sha, run_id=101, *, status="completed", conclusion="success",
                         path=".github/workflows/macos-postmerge.yml",
                         repo="acme/shop", head_branch="main", event="schedule",
                         expired=False, artifact_name=None):
    name = artifact_name or f"macos-postmerge-{sha}"
    return {
        f"actions/artifacts?name=macos-postmerge-{sha}&per_page=100": {
            "total_count": 1,
            "artifacts": [{
                "name": name,
                "expired": expired,
                "workflow_run": {"id": run_id},
            }],
        },
        f"actions/runs/{run_id}": {
            "id": run_id,
            "path": path,
            "head_repository": {"full_name": repo},
            "head_branch": head_branch,
            "event": event,
            "status": status,
            "conclusion": conclusion,
        },
    }


class TrunkHoldMacosPostmergeGate(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="ls-trunk-hold-")
        self.root = Path(self.tmp.name)
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir()
        self.gh = self.bin_dir / "gh"
        self.gh.write_text(FAKE_GH, encoding="utf-8")
        self.gh.chmod(self.gh.stat().st_mode | stat.S_IXUSR)
        policy_dir = self.root / "policy" / ".langspan"
        policy_dir.mkdir(parents=True)
        (policy_dir / "promotion.json").write_text(json.dumps({
            "workflow": "check.yml",
            "hosted_policy": [],
            "jobs": ["Linux"],
        }), encoding="utf-8")
        self.policy_root = self.root / "policy"

    def tearDown(self):
        self.tmp.cleanup()

    def run_check(self, event_name, event_payload, api_map, *, graphql=None,
                  cwd=None, extra_env=None):
        state_path = self.root / "gh-state.json"
        state_path.write_text(
            json.dumps({"api": api_map, "graphql": graphql or {}}),
            encoding="utf-8",
        )
        event_path = self.root / "event.json"
        event_path.write_text(json.dumps(event_payload), encoding="utf-8")
        env = dict(os.environ)
        env.update({
            "PATH": f"{self.bin_dir}:{os.environ.get('PATH', '')}",
            "FAKE_GH_STATE": str(state_path),
            "GH_REPO": "acme/shop",
            "GITHUB_EVENT_NAME": event_name,
            "GITHUB_EVENT_PATH": str(event_path),
            "POLICY_ROOT": str(self.policy_root),
        })
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), "check"],
            cwd=cwd or self.root,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def pr_event(self, branch, sha=PROMOTED_SHA, number=17, repo="acme/shop"):
        return {
            "pull_request": {
                "number": number,
                "head": {"sha": sha, "ref": branch, "repo": {"full_name": repo}},
                "base": {"ref": "main"},
            }
        }

    def pr_api(self, sha=PROMOTED_SHA, number=17):
        return {
            f"pulls/{number}": {
                "head": {"sha": sha},
                "base": {"ref": "main"},
            }
        }

    def test_promotion_pr_with_green_macos_postmerge_on_exact_sha_passes(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **make_push_api(PROMOTED_SHA),
            **make_macos_postmerge(PROMOTED_SHA, event="workflow_dispatch", head_branch="trunk"),
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_promotion_pr_with_no_macos_postmerge_run_fails_naming_sha_and_how_to_start(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **make_push_api(PROMOTED_SHA),
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertNotEqual(result.returncode, 0, "must fail without a macos-postmerge run")
        self.assertIn(PROMOTED_SHA, result.stderr)
        self.assertIn(f"gh workflow run macos-postmerge.yml -f sha={PROMOTED_SHA}", result.stderr)

    def test_promotion_pr_with_failed_macos_postmerge_run_fails(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **make_push_api(PROMOTED_SHA),
            **make_macos_postmerge(PROMOTED_SHA, conclusion="failure"),
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertNotEqual(result.returncode, 0, "must fail on a failed macos-postmerge run")
        self.assertIn(PROMOTED_SHA, result.stderr)
        self.assertIn("gh workflow run macos-postmerge.yml", result.stderr)

    def test_promotion_pr_with_green_macos_postmerge_only_on_another_sha_fails(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **make_push_api(PROMOTED_SHA),
            **make_macos_postmerge(OTHER_SHA),
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertNotEqual(result.returncode, 0, "must fail when only another SHA has a green run")
        self.assertIn(PROMOTED_SHA, result.stderr)

    def test_promotion_pr_rejects_wrong_workflow_foreign_repo_expired_or_feature_branch(self):
        cases = [
            ("wrong workflow", {"path": ".github/workflows/other.yml"}),
            ("foreign repo", {"repo": "evil/shop"}),
            ("feature branch", {"head_branch": "feat/spoof"}),
            ("expired artifact", {"expired": True}),
            ("mismatched artifact name", {"artifact_name": f"macos-postmerge-{OTHER_SHA}"}),
            ("in progress", {"status": "in_progress", "conclusion": None}),
        ]
        for label, kwargs in cases:
            with self.subTest(label):
                api_map = {
                    **self.pr_api(PROMOTED_SHA),
                    **make_push_api(PROMOTED_SHA),
                    **make_macos_postmerge(PROMOTED_SHA, **kwargs),
                }
                result = self.run_check(
                    "pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map
                )
                self.assertNotEqual(result.returncode, 0, label)

    def test_promotion_pr_passes_when_later_retry_run_is_green(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **make_push_api(PROMOTED_SHA),
            f"actions/artifacts?name=macos-postmerge-{PROMOTED_SHA}&per_page=100": {
                "total_count": 2,
                "artifacts": [
                    {"name": f"macos-postmerge-{PROMOTED_SHA}", "expired": False, "workflow_run": {"id": 101}},
                    {"name": f"macos-postmerge-{PROMOTED_SHA}", "expired": False, "workflow_run": {"id": 102}},
                ],
            },
            "actions/runs/101": {
                "id": 101,
                "path": ".github/workflows/macos-postmerge.yml",
                "head_repository": {"full_name": "acme/shop"},
                "head_branch": "main",
                "event": "schedule",
                "status": "completed",
                "conclusion": "failure",
            },
            "actions/runs/102": {
                "id": 102,
                "path": ".github/workflows/macos-postmerge.yml",
                "head_repository": {"full_name": "acme/shop"},
                "head_branch": "main",
                "event": "workflow_dispatch",
                "status": "completed",
                "conclusion": "success",
            },
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_non_promotion_release_and_fixture_prs_are_unaffected(self):
        for branch in [
            "fix/ordinary-change",
            "release-please--branches--main--components--langspan",
            "release-fixtures/v0.55.0",
        ]:
            with self.subTest(branch):
                api_map = self.pr_api(PROMOTED_SHA)
                result = self.run_check("pull_request", self.pr_event(branch), api_map)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def superseded_api(self, *, head=OTHER_SHA, base="main", ref=None, repo="acme/shop",
                       state="open", number=17):
        return {
            f"pulls/{number}": {
                "number": number,
                "state": state,
                "head": {"sha": head, "ref": ref or "release-please--branches--main",
                         "repo": {"full_name": repo}},
                "base": {"ref": base},
            }
        }

    def test_a_newer_head_on_the_same_pull_request_ends_the_run_with_a_notice(self):
        # Run 48696486348: release-please pushed a second commit onto its
        # pull request, and the first head's hold failed instead of passing
        # the judgement to the newer run.
        for branch in ["release-please--branches--main", f"promote/{PROMOTED_SHA[:12]}"]:
            with self.subTest(branch):
                result = self.run_check(
                    "pull_request", self.pr_event(branch),
                    self.superseded_api(ref=branch),
                )
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn(f"superseded by {OTHER_SHA}", result.stdout)
                self.assertIn("nothing to judge", result.stdout)

    def test_any_other_change_during_admission_still_fails(self):
        branch = "release-please--branches--main"
        cases = [
            ("base changed with the head", {"base": "trunk"}),
            ("base changed alone", {"head": PROMOTED_SHA, "base": "trunk"}),
            ("head moved to another branch", {"ref": "feat/other"}),
            ("head moved to another repository", {"repo": "evil/shop"}),
            ("pull request closed", {"state": "closed"}),
            ("head is not a commit", {"head": "not-a-sha"}),
        ]
        for label, kwargs in cases:
            with self.subTest(label):
                result = self.run_check(
                    "pull_request", self.pr_event(branch), self.superseded_api(**kwargs),
                )
                self.assertNotEqual(result.returncode, 0, label)
                self.assertIn("pull request changed during admission", result.stderr, label)

    def _make_merge_group_repo(self):
        repo = self.root / "repo"
        repo.mkdir()
        git_env = {
            **os.environ,
            "GIT_AUTHOR_NAME": "Test",
            "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Test",
            "GIT_COMMITTER_EMAIL": "test@example.invalid",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
        }
        def git(*args):
            return subprocess.check_output(["git", *args], cwd=repo, env=git_env, text=True).strip()
        git("init", "-q", "-b", "main")
        (repo / ".langspan").mkdir()
        (repo / ".github" / "workflows").mkdir(parents=True)
        (repo / ".langspan" / "promotion.json").write_text(json.dumps({
            "workflow": "check.yml",
            "hosted_policy": [],
            "jobs": ["Linux"],
        }), encoding="utf-8")
        (repo / ".github" / "workflows" / "check.yml").write_text("name: Check\n", encoding="utf-8")
        git("add", ".")
        git("commit", "-q", "-m", "base")
        base = git("rev-parse", "HEAD")
        git("checkout", "-q", "-b", "trunk")
        (repo / "change.txt").write_text("promoted\n", encoding="utf-8")
        git("add", "change.txt")
        git("commit", "-q", "-m", "promoted")
        head = git("rev-parse", "HEAD")
        tree = git("rev-parse", "HEAD^{tree}")
        group = git("commit-tree", tree, "-p", base, "-p", head, "-m", "merge group")
        return repo, base, head, group

    def test_merge_group_requires_macos_postmerge_for_promotion_and_not_for_release_pr(self):
        repo, base, head, group = self._make_merge_group_repo()
        base_api = {
            "git/ref/heads/main": {"object": {"sha": base}},
            "git/ref/heads/trunk": {"object": {"sha": head}},
            "actions/runs/50": {
                "id": 50,
                "event": "merge_group",
                "head_sha": group,
                "run_attempt": 1,
                "path": ".github/workflows/check.yml",
                "head_repository": {"full_name": "acme/shop"},
                "status": "completed",
                "conclusion": "success",
            },
            "actions/runs/50/attempts/1/jobs?per_page=100": {
                "total_count": 1,
                "jobs": [{
                    "name": "Linux",
                    "run_id": 50,
                    "head_sha": group,
                    "status": "completed",
                    "conclusion": "success",
                }],
            },
            "issues?state=open&labels=trunk-red&sort=created&direction=asc&per_page=1": [],
            **make_push_api(head),
        }
        event = {"merge_group": {"base_ref": "refs/heads/main", "base_sha": base, "head_sha": group}}
        extra = {
            "QUEUE_BRANCH": "main",
            "GITHUB_SHA": group,
            "GITHUB_RUN_ID": "50",
            "GITHUB_RUN_ATTEMPT": "1",
            "POLICY_ROOT": str(repo),
        }
        promo_graphql = {
            "repository": {"mergeQueue": {"entries": {"nodes": [{
                "baseCommit": {"oid": base},
                "headCommit": {"oid": group},
                "pullRequest": {
                    "headRefName": f"promote/{head[:12]}",
                    "headRefOid": head,
                    "isCrossRepository": False,
                },
            }]}}}
        }
        missing = self.run_check("merge_group", event, base_api, graphql=promo_graphql, cwd=repo, extra_env=extra)
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn(head, missing.stderr)

        with_macos = {**base_api, **make_macos_postmerge(head)}
        passed = self.run_check("merge_group", event, with_macos, graphql=promo_graphql, cwd=repo, extra_env=extra)
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)

        release_graphql = {
            "repository": {"mergeQueue": {"entries": {"nodes": [{
                "baseCommit": {"oid": base},
                "headCommit": {"oid": group},
                "pullRequest": {
                    "headRefName": "release-please--branches--main--components--langspan",
                    "headRefOid": head,
                    "isCrossRepository": False,
                },
            }]}}}
        }
        release_ok = self.run_check("merge_group", event, base_api, graphql=release_graphql, cwd=repo, extra_env=extra)
        self.assertEqual(release_ok.returncode, 0, release_ok.stdout + release_ok.stderr)

    def test_promotion_pr_with_an_unfinished_trunk_run_still_fails(self):
        api_map = {
            **self.pr_api(PROMOTED_SHA),
            **trunk_runs(PROMOTED_SHA, status="in_progress", conclusion=None),
            **make_macos_postmerge(PROMOTED_SHA),
        }
        result = self.run_check("pull_request", self.pr_event(f"promote/{PROMOTED_SHA[:12]}"), api_map)
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"trunk has no completed pass on {PROMOTED_SHA}", result.stderr)


WATCH = SCRIPT.with_name("watch-merge-queue.py")
LEDGER = "git/matching-refs/langspan/queue/" + "main".encode().hex() + "/"


def trunk_runs(sha, *, status="completed", conclusion="success", count=1):
    runs = make_push_api(sha)
    key = f"actions/workflows/check.yml/runs?event=push&head_sha={sha}&per_page=2"
    rows = runs[key]["workflow_runs"] * count
    for row in rows:
        row.update(status=status, conclusion=conclusion)
    runs[key] = {"total_count": count, "workflow_runs": rows}
    return runs


class WatchMergeQueueTrunkPending(unittest.TestCase):
    setUp = TrunkHoldMacosPostmergeGate.setUp
    tearDown = TrunkHoldMacosPostmergeGate.tearDown

    def watch(self, api_map, *, dequeues=()):
        api_map = {
            "issues?state=open&labels=trunk-red&sort=created&direction=asc&per_page=1": [],
            "git/ref/heads/trunk": {"object": {"sha": PROMOTED_SHA}},
            LEDGER + "dequeue/": [[{"ref": "refs/" + LEDGER[len("git/matching-refs/"):] + "dequeue/" + name,
                                    "object": {"type": "commit", "sha": OTHER_SHA}} for name in dequeues]],
            LEDGER + "enqueue/": [[]],
            "pulls?base=main&state=closed&sort=updated&direction=desc&per_page=100&page=1": [],
            **api_map,
        }
        graphql = {"repository": {"mergeQueue": {"entries": {
            "pageInfo": {"hasNextPage": False, "endCursor": None}, "nodes": []}}}}
        state_path = self.root / "gh-state.json"
        state_path.write_text(json.dumps({"api": api_map, "graphql": graphql}), encoding="utf-8")
        event_path = self.root / "event.json"
        event_path.write_text("{}", encoding="utf-8")
        env = dict(os.environ)
        env.update({
            "PATH": f"{self.bin_dir}:{os.environ.get('PATH', '')}",
            "FAKE_GH_STATE": str(state_path),
            "GH_REPO": "acme/shop",
            "QUEUE_BRANCH": "main",
            "GITHUB_EVENT_PATH": str(event_path),
            "POLICY_ROOT": str(self.policy_root),
        })
        return subprocess.run([sys.executable, "-I", "-B", str(WATCH)], cwd=self.root, env=env,
                              capture_output=True, text=True, check=False)

    def test_a_trunk_commit_without_a_finished_run_is_pending_not_red(self):
        cases = [
            ("in progress", trunk_runs(PROMOTED_SHA, status="in_progress", conclusion=None)),
            ("queued", trunk_runs(PROMOTED_SHA, status="queued", conclusion=None)),
            ("not created yet", trunk_runs(PROMOTED_SHA, count=0)),
        ]
        for label, runs in cases:
            with self.subTest(label):
                result = self.watch(runs)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('"result": "pending"', result.stdout, label)
                self.assertNotIn("unreadable_health", result.stdout, label)
                self.assertNotIn("hold_detected", result.stdout, label)

    def test_a_finished_trunk_pass_is_healthy(self):
        result = self.watch(trunk_runs(PROMOTED_SHA))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn('"result": "pending"', result.stdout)

    def test_real_trunk_failures_still_fail(self):
        cases = [
            ("failed run", trunk_runs(PROMOTED_SHA, conclusion="failure")),
            ("cancelled run", trunk_runs(PROMOTED_SHA, conclusion="cancelled")),
            ("two runs", trunk_runs(PROMOTED_SHA, status="in_progress", conclusion=None, count=2)),
            ("unreadable runs", {}),
        ]
        for label, runs in cases:
            with self.subTest(label):
                result = self.watch(runs)
                self.assertNotEqual(result.returncode, 0, label)
                self.assertIn("unreadable_health", result.stdout, label)
                self.assertNotIn('"result": "pending"', result.stdout, label)
                self.assertIn("review recorded merges or unresolved evidence", result.stderr, label)

    def test_unresolved_queue_evidence_still_fails_while_trunk_is_pending(self):
        entry = "7/" + "PR_7".encode().hex() + "/" + "ENTRY".encode().hex()
        result = self.watch(trunk_runs(PROMOTED_SHA, status="in_progress", conclusion=None),
                            dequeues=[entry])
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("unresolved_entry", result.stdout)
        self.assertIn("review outstanding queue receipts", result.stderr)


if __name__ == "__main__":
    unittest.main()
