"""The cross-machine arm (issue #172): the sessions split between two
participants, each with its own coordinator and clone, that share only a Git
remote.

TwoMachinesUnit runs in process. TwoMachinesDryRun runs a real dry-run trial
through driver.py with the stand-in agent: what it verifies is that two real
coordinators exchange work through LangSpan's Git-ref transport on a real
bare remote and that every session is told of the other participant's
sessions, so it needs Git, sockets and child processes. No model runs.
"""

import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import driver
import standin_agent
import two_machines
from test_driver import langspan_binary

HERE = Path(__file__).resolve().parent
ARM = two_machines.ARM


class TwoMachinesUnit(unittest.TestCase):
    def test_standin_hears_remote_work_until_it_disappears(self):
        session = standin_agent.Session({}, None)
        work = {"host": "claude-code", "session": "12345678", "branch_ref": None,
                "summary": "Change the date format", "editing": [], "recent": ["dates.py"]}
        peer = {"name": "mB", "work": work, "overlap": [], "received_age_ms": 0}

        def brief(remote):
            return subprocess.CompletedProcess([], 0, json.dumps({"outcome": {"briefing": {"remote": remote}}}))

        with mock.patch.dict(standin_agent.os.environ, LANGSPAN_STATE_DIR="/state"), \
                mock.patch.object(standin_agent.shutil, "which", return_value="langspan"), \
                mock.patch.object(subprocess, "run", side_effect=[brief([]), brief([peer]), brief([])]):
            self.assertEqual(standin_agent.briefed_peers(session), {})
            active = standin_agent.briefed_peers(session)
            self.assertEqual(len(active), 1)
            name, row = next(iter(active.items()))
            self.assertEqual(row["task"], "Change the date format")
            self.assertTrue(row["edited"])
            self.assertFalse(row["ended"])
            self.assertTrue(standin_agent.briefed_peers(session)[name]["ended"])

    def test_sessions_alternate_between_the_participants(self):
        self.assertEqual([two_machines.machine(index) for index in range(1, 6)], ["mA", "mB", "mA", "mB", "mA"])

    def test_a_session_is_denied_both_clones_and_their_remote(self):
        work = Path("/w")
        names = sorted(path.name for path in driver.peer_paths(work, 3, 2, ARM))
        self.assertEqual(names, ["integration", "mA", "mB", "origin.git", "repo", "s1", "s3", "shared", "skill-home"])
        self.assertIn(work / "origin.git", driver.repair_denied_paths(work, 3, ARM))
        self.assertNotIn(work / "mA", driver.peer_paths(work, 3, 2, "langspan"))

    def test_each_session_uses_its_participants_coordinator_and_memory_folder(self):
        plan = driver.make_plan(ARM, "discovered_change", 2, 1)
        plan.update(langspan="/bin/langspan", state_dir="/tmp/a", state_dirs={"mA": "/tmp/a", "mB": "/tmp/b"})
        self.assertEqual([driver.session_env(plan, {"PATH": "/bin"}, index=index)["LANGSPAN_STATE_DIR"]
                          for index in (1, 2)], ["/tmp/a", "/tmp/b"])
        self.assertEqual([driver.memory_directory(ARM, "/w", index).name for index in (1, 2, 3)], ["mA", "mB", "mA"])
        self.assertEqual(plan["isolation"], "worktree")

    def test_push_contention_is_refused(self):
        with self.assertRaisesRegex(ValueError, "does not run push_contention"):
            driver.make_plan(ARM, "push_contention", 2, 1)

    def test_the_exchange_counts_each_participants_publications_and_receipts(self):
        def event(kind):
            return {"seq": 1, "event": {"type": kind}}
        logs = {"mA": [event("remote_published"), event("remote_published"), event("remote_observed"),
                       event("session_registered")], "mB": None}
        self.assertEqual(two_machines.exchange(logs), {"mA": {"published": 2, "observed": 1}, "mB": None})


class TwoMachinesDryRun(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="langspan-remote-dry-")
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def test_dry_run_every_session_is_told_of_the_other_participants_sessions(self):
        # Five sessions, so each participant has sessions outside the
        # workspace it publishes from. LangSpan's notice of an uncommitted
        # signature does not cross the remote, so a stand-in waiting for it
        # waits until 30 s before its time limit: keep that limit short.
        n = 5
        output = self.root / "out"
        argv = [sys.executable, "-B", str(HERE / "driver.py"), "--arm", ARM, "--family", "discovered_change",
                "--sessions", str(n), "--seed", "11", "--time-limit", "120", "--run", "--output", str(output),
                "--langspan", str(langspan_binary())]
        done = subprocess.run(argv, capture_output=True, text=True, timeout=900)
        record_path = output / "record.json"
        self.assertTrue(record_path.is_file(), done.stdout + done.stderr)
        found = json.loads(record_path.read_text())
        driver.validate(found, driver.load_schema())
        self.assertNotIn("error", found, found.get("error"))
        self.assertEqual((found["arm"], found["isolation"], found["status"]), (ARM, "worktree", "succeeded"))
        self.assertNotEqual(found["integrated_tests"], "unknown")
        self.assertEqual(found["refusals"]["sessions_registered"], n)
        self.assertEqual(found["context_added"]["status"], "reported", found["context_added"])
        self.assertEqual(found["evidence"]["events"], ["events-mA.jsonl", "events-mB.jsonl"])
        for name, counts in found["remote_exchange"].items():
            self.assertGreater(counts["published"], 0, (name, counts))
            self.assertGreater(counts["observed"], 0, (name, counts))
        manifest = json.loads((output / "manifest.json").read_text())
        agents = next(iter(manifest["items"][0]["arms"].values()))["agents"]
        commons = [subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=a["cwd"],
                                  capture_output=True, text=True, check=True).stdout.strip() for a in agents]
        self.assertEqual([Path(common).parent.name for common in commons], ["mA", "mB", "mA", "mB", "mA"])
        for index, task in enumerate(found["tasks"], 1):
            other = two_machines.machine(index + 1)
            told = set()
            for line in (output / task["hook_log"]).read_text().splitlines():
                stdout = json.loads(line).get("stdout") or ""
                told.update((name, int(peer)) for name, peer in re.findall(
                    r'\\*"(m[AB])\\*"\'s claude-code session \w+ on another machine on branch \\*"bench/s(\d+)',
                    stdout))
            self.assertTrue(told, "session %d was told of no session of %s" % (index, other))
            self.assertEqual({(name, two_machines.machine(peer)) for name, peer in told}, {(other, other)},
                             (index, told))


if __name__ == "__main__":
    unittest.main()
