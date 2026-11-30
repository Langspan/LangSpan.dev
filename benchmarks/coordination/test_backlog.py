"""The backlog family and its scorer (issue #879)."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import backlog
import driver
import shared_checkout as shared
import tasks
from test_driver import langspan_binary

HERE = Path(__file__).resolve().parent
TEST = "python3 -c 'import sys; sys.exit(open(\"ok\").read() != \"yes\")'"


def apply(tree, ops):
    """Make a stand-in edit list in TREE, as the stand-in does without hooks."""
    for op in ops:
        for name in op.get("paths", [op.get("path")]):
            path = tree / name
            if op["op"] == "write":
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(op["content"])
            else:
                path.write_text(path.read_text().replace(op["old"], op["new"], -1 if op.get("all") else 1))


class BacklogFamily(unittest.TestCase):
    def test_the_queue_mixes_every_pool_with_three_items_per_session_and_claims_read_back(self):
        # Pure: plans and text, no process.
        for seed in range(20):
            items = tasks.backlog(seed)
            self.assertEqual(items, tasks.backlog(seed))
            self.assertGreaterEqual(len(items), 3 * max(tasks.BACKLOG_SESSIONS))
            self.assertEqual({item["role"] for item in items}, {"rename", "new_caller", "changer", "dependent",
                                                                "contradiction", "same_file", "control"})
            owned = [unit for item in items for unit in item["owns"]]
            self.assertEqual(len(owned), len(set(owned)), seed)
        text = tasks.backlog_markdown(items).replace("- [ ] 2. ", "- [3] 2. ").replace("- [ ] 5. ", "- [4, 7] 5. ")
        self.assertEqual(tasks.claims(text, 6), [[], [3], [], [], [4, 7], []])
        self.assertEqual(tasks.claims(None, 2), [[], []])

    def test_only_the_shared_arms_with_8_or_10_sessions_run_it_for_up_to_4_hours(self):
        plan = driver.make_plan("langspan_shared", "backlog", 10, 1, langspan_given=True)
        self.assertEqual((plan["time_limit_s"], plan["backlog"]), (driver.BACKLOG_TIME_LIMIT, tasks.backlog(1)))
        self.assertIn("`- [ ]` becomes `- [4]`", plan["prompts"][3])
        self.assertEqual(driver.make_plan("shared", "push_contention", 5, 1)["time_limit_s"], driver.TIME_LIMIT)
        for arm, sessions, limit in (("langspan", 8, None), ("shared", 5, None), ("shared", 8, 14401)):
            with self.assertRaises(ValueError):
                driver.make_plan(arm, "backlog", sessions, 1, time_limit=limit)
        with self.assertRaises(ValueError):
            driver.make_plan("shared", "push_contention", 5, 1, time_limit=3601)

    def test_the_oracle_judges_every_item_of_the_combined_tree_with_who_claimed_it(self):
        # Runs oracle.py and the fixture's tests as processes, as the driver does.
        plan = driver.make_plan("shared", "backlog", 8, 3)
        items = plan["backlog"]
        lines = tasks.backlog_markdown(items).splitlines()
        plan.update(family="backlog", integration=[{"session": i, "merged": True, "files": []} for i in range(1, 9)],
                    claims=[[number % 8 + 1] for number in range(1, len(items) + 1)])
        with tempfile.TemporaryDirectory() as work:
            for skip in (None, "rename"):
                with self.subTest(skip=skip):
                    tree = Path(work) / str(skip)
                    shutil.copytree(HERE / "fixture", tree, ignore=shutil.ignore_patterns("__pycache__"))
                    # Each item's informed edit, the interface changes first.
                    for number, item in sorted(enumerate(items, 1), key=lambda pair: not pair[1].get("leads")):
                        others = "\n".join(line for line in lines if not line.startswith("- [ ] %d. " % number))
                        told = "trigger" in item and (re.search(item["trigger"], others) or item["role"] == "dependent")
                        if item["role"] != skip:
                            apply(tree, item["standin"]["follow" if told else "ignore"])
                    (Path(work) / "plan.json").write_text(json.dumps(plan))
                    out = Path(work) / ("%s.json" % skip)
                    subprocess.run([sys.executable, "-I", "-B", str(HERE / "oracle.py"), str(Path(work) / "plan.json"),
                                    str(tree), str(out)], capture_output=True, timeout=300)
                    verdict = json.loads(out.read_text())
                    self.assertEqual([(entry["item"], entry["sessions"]) for entry in verdict["tasks"]],
                                     list(zip(range(1, len(items) + 1), plan["claims"])))
                    rejected = [items[entry["item"] - 1]["role"] for entry in verdict["tasks"] if not entry["accepted"]]
                    if skip is None:
                        self.assertEqual((verdict["integrated_tests"], rejected), ("passed", []), verdict)
                    else:
                        # The undone rename fails, and so does every new caller of its new name.
                        self.assertEqual(verdict["integrated_tests"], "failed")
                        self.assertEqual(set(rejected), {"rename", "new_caller"}, verdict)
                        self.assertTrue(any("load_config" in c for c in verdict["semantic_conflicts"]), verdict)


class BacklogDryRun(unittest.TestCase):
    """Real stand-in sessions in one checkout, through LangSpan's real hooks
    and coordinator in the langspan_shared arm, landing on a real bare
    remote: what is verified is that 8 sessions drawing from one queue claim
    and land every item, and that the record carries each item's verdict and
    the remote's score."""

    def test_dry_run_eight_sessions_work_through_the_backlog_in_each_shared_arm(self):
        for arm in driver.SHARED_ARMS:
            with self.subTest(arm=arm), tempfile.TemporaryDirectory() as root:
                output = Path(root) / arm
                argv = [sys.executable, "-B", str(HERE / "driver.py"), "--arm", arm, "--family", "backlog",
                        "--sessions", "8", "--seed", "11", "--time-limit", "600", "--run", "--output", str(output)]
                if arm in driver.LANGSPAN_ARMS:
                    argv += ["--langspan", str(langspan_binary())]
                done = subprocess.run(argv, capture_output=True, text=True, timeout=900)
                self.assertEqual(done.returncode, 0, done.stdout[-3000:] + done.stderr[-3000:])
                found = json.loads((output / "record.json").read_text())
                driver.validate(found, driver.load_schema())
                self.assertNotIn("error", found, found.get("error"))
                self.assertEqual((found["status"], found["tool_check"]["status"]), ("succeeded", "passed"))
                items = found["backlog"]["items"]
                self.assertEqual(len(items), found["tasks_total"])
                self.assertGreaterEqual(len(items), 24)
                # The sessions ran the queue empty. Which claims landed is a race
                # the record reports as origin main holds it, spread over sessions.
                work = output / "work"
                self.assertNotIn("- [ ] ", (work / "trunk" / tasks.BACKLOG_FILE).read_text())
                landed = driver.git("show", "main:" + tasks.BACKLOG_FILE, cwd=work / "origin.git").stdout
                self.assertEqual([item["sessions"] for item in items], tasks.claims(landed, len(items)))
                claimed = {session for item in items for session in item["sessions"]}
                self.assertTrue(len(claimed) > 1 and claimed <= set(range(1, 9)), claimed)
                score = found["backlog"]["score"]
                self.assertTrue(score["landed"] and all(row["commits"] for row in score["landed"]), score)
                self.assertEqual(found["repair"]["status"], "not_run")
                self.assertEqual([row["session"] for row in found["backlog"]["rework"]], list(range(1, 9)))
                figures = driver.summarize([found])[0]["backlog"]
                self.assertEqual((figures["verified_commits"], figures["breakages"], figures["verified_per_hour"]),
                                 (score["verified_commits"], score["breakages"], [score["verified_per_hour"]]))
                self.assertEqual(figures["rework_episodes"],
                                 sum(row["episodes"] for row in found["backlog"]["rework"]))


class BacklogScore(unittest.TestCase):
    """The scorer against a real bare remote, real commits and real test
    runs: what is verified is Git's history and the exit status of a
    command run on each tree."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        work = Path(tmp.name)
        seed = work / "seed"
        seed.mkdir()
        shared.git(seed, "init", "-q", "-b", "main")
        shared.identify(seed)
        (seed / "ok").write_text("yes")
        shared.git(seed, "add", "ok")
        shared.git(seed, "commit", "-q", "-m", "start")
        self.origin = work / "origin.git"
        self.a, self.b = shared.prepare(work, seed, ("a", "b"))

    def commit(self, clone, name, ok="yes"):
        (clone / "ok").write_text(ok)
        (clone / name).write_text(name)
        shared.git(clone, "add", "ok", name)
        shared.git(clone, "commit", "-q", "-m", name)
        return shared.git(clone, "rev-parse", "HEAD").stdout.strip()

    def test_a_broken_landing_is_counted_though_a_later_one_repairs_it(self):
        for name, ok in (("one", "yes"), ("two", "no"), ("three", "yes")):
            self.commit(self.a, name, ok)
            shared.git(self.a, "push", "-q", "origin", "main")
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([row["verified"] for row in result["landed"]], [True, False, True])
        self.assertEqual((result["verified_commits"], result["breakages"]), (2, 1))

    def test_one_push_of_two_commits_is_one_landing_of_both(self):
        first, second = self.commit(self.a, "one"), self.commit(self.a, "two")
        shared.git(self.a, "push", "-q", "origin", "main")
        third = self.commit(self.a, "three")
        shared.git(self.a, "push", "-q", "origin", "main")
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([row["commits"] for row in result["landed"]], [[first, second], [third]])
        self.assertEqual(result["verified_commits"], 3)

    def test_a_merge_push_lands_the_pushers_commit_and_keeps_the_peers(self):
        # "Fetch, merge, push again" leaves the pusher's own commit as the
        # merge's first parent, so main's first-parent chain skips the peer's.
        peer = self.commit(self.a, "peer")
        shared.git(self.a, "push", "-q", "origin", "main")
        own = self.commit(self.b, "own")
        shared.git(self.b, "fetch", "-q", "origin")
        shared.git(self.b, "merge", "-q", "--no-edit", "origin/main")
        shared.git(self.b, "push", "-q", "origin", "main")
        merge = shared.git(self.b, "rev-parse", "HEAD").stdout.strip()
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([(row["head"], row["commits"]) for row in result["landed"]],
                         [(peer, [peer]), (merge, [own])])
        self.assertEqual((result["verified_commits"], result["breakages"]), (2, 0))


class BacklogRework(unittest.TestCase):
    """One real Claude Code session's pushes against a real bare remote,
    recorded with `claude -p` and reduced to the fields the reader uses,
    then replayed with no model call. What is verified is where each rework
    episode starts and ends in the transcript."""

    def setUp(self):
        recording = json.loads((HERE / "testdata" / "backlog-rework" / "claude-pushes.json").read_text())
        self.events, self.landed = recording["transcript"], recording["landed"]
        # Each model call's usage, in order: 0 a rejected push; 1, 2 fetch and
        # merge; 3 a push that broke main; 4 the fix; 5 a verified push; 6, 7 a
        # peer's push and a new commit; 8 a rejected push; 9 the last reply.
        self.calls = list({e["message"]["id"]: e["message"]["usage"]
                           for e in self.events if e["type"] == "assistant"}.values())
        self.assertEqual(len(self.calls), 10)

    def tokens(self, *calls):
        return {name: sum(self.calls[i][key] for i in calls) for name, key in driver.TOKEN_FIELDS.items()}

    def test_an_episode_runs_from_a_rejected_push_past_a_broken_landing_to_the_next_verified_one(self):
        self.assertEqual(driver.rework_episodes(self.events, self.landed),
                         {"episodes": 2, "unmatched": 0, "tokens": self.tokens(1, 2, 3, 4, 5, 9)})

    def test_an_episode_no_verified_landing_closes_counts_to_the_session_end(self):
        landed = [dict(row, verified=False) for row in self.landed]
        self.assertEqual(driver.rework_episodes(self.events, landed),
                         {"episodes": 1, "unmatched": 0, "tokens": self.tokens(*range(1, 10))})

    def test_a_landing_whose_head_no_row_names_neither_opens_nor_closes_one(self):
        self.assertEqual(driver.rework_episodes(self.events, []),
                         {"episodes": 1, "unmatched": 2, "tokens": self.tokens(*range(1, 10))})


if __name__ == "__main__":
    unittest.main()
