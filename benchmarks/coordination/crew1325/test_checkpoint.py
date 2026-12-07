import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

from arms import arm
from campaign import Campaign
from test_campaign import ROLES, evidence
from checkpoint import attempts, coordinator_events, host_settings, prompt


class CheckpointTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp_path = Path(directory.name)

    def test_rehearse_two_pairs_with_one_repair_per_slot(self):
        book = Campaign.create(self.tmp_path, "1"*40, "2"*40)
        fixture = Path(__file__).resolve().parents[1] / "testdata/codex/session.jsonl"
        usage = json.loads(fixture.read_text().splitlines()[-1])["usage"]
        calls = []

        def stub(repo, env, text, seconds, log, lead):
            calls.append((text, seconds, lead))
            log.write_text(json.dumps({"type": "thread.started", "thread_id": "lead"}) + "\n")
            sessions = Path(env["CODEX_HOME"]) / "sessions"
            sessions.mkdir(parents=True, exist_ok=True)
            for thread in ("lead", "worker1", "worker2", "worker3"):
                count = 2 if lead == thread else 1
                records = [
                    {"type": "session_meta", "payload": {"id": thread}},
                    {"type": "turn_context", "payload": {"model": "gpt-6.2-sol", "effort": "medium"}},
                    {"type": "event_msg", "payload": {"type": "token_count", "info": {
                        "total_token_usage": {key: value * count for key, value in usage.items()}}}},
                    {"type": "event_msg", "payload": {"type": "task_complete"}},
                ]
                (sessions / (thread + ".jsonl")).write_text("\n".join(map(json.dumps, records)))
            return 0

        for name, bundle in zip("ABBA", "IISS"):
            calls.clear()
            row = book.start()
            self.assertEqual((row["arm"], row["bundle"]), (name, bundle))
            evidence = self.tmp_path / str(row["slot"])
            evidence.mkdir()
            with arm(name, os.environ.get("LANGSPAN_BENCH_LANGSPAN")) as (repo, env, receipt):
                result = attempts(row, repo, env, evidence, book, stub)
                if name == "B":
                    coordinator_events(repo, env, evidence / "events.jsonl")
                    self.assertGreater((evidence / "events.jsonl").stat().st_size, 0)
            self.assertTrue(result == "failed" and receipt["reset"])
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[0], (prompt(bundle), 1200, None))
            self.assertEqual(calls[1][1:], (600, "lead"))
            self.assertIn(bundle + "2", calls[1][0])
            for phase in ("first", "repair"):
                self.assertFalse(json.loads((evidence / (phase + ".json")).read_text())["combined"])
                self.assertGreater((evidence / (phase + ".bundle")).stat().st_size, 0)
            self.assertEqual(book.status()["slots"][-1]["repair"], 155505)
            evidence(book, row, {r: 155505 * (2 if r == "lead" else 1) for r in ROLES},
                     dict(first=4 * 155505, repair=155505, evaluation=0, rescue=0))
            book.close(row["slot"], result, 5 * 155505, "fixture")
        self.assertEqual(book.status()["checkpoint"], "continue")
        self.assertEqual(book.status()["spent"], 20 * 155505)

    @unittest.skipUnless(shutil.which("codex"), "requires the Codex sandbox command")
    def test_host_can_commit_and_only_installed_arm_reaches_its_coordinator_native(self):
        self.host_can_commit_and_only_installed_arm_reaches_its_coordinator("A")

    @unittest.skipUnless(shutil.which("codex"), "requires the Codex sandbox command")
    def test_host_can_commit_and_only_installed_arm_reaches_its_coordinator_installed(self):
        self.host_can_commit_and_only_installed_arm_reaches_its_coordinator("B")

    def host_can_commit_and_only_installed_arm_reaches_its_coordinator(self, name):
        with arm(name, os.environ.get("LANGSPAN_BENCH_LANGSPAN")) as (repo, env, receipt):
            home = Path(env["CODEX_HOME"])
            home.mkdir(exist_ok=True)
            config = home / "config.toml"
            original = config.read_text() if config.exists() else ""
            config.write_text(host_settings(repo, env, self.tmp_path) + original)
            protected = self.tmp_path / "oracle"
            protected.write_text("independent")
            def sandbox(*command):
                return subprocess.run(["codex", "sandbox", "--", *command], cwd=repo, env=env,
                                      capture_output=True, timeout=20)
            self.assertNotEqual(sandbox("cat", str(protected)).returncode, 0)
            self.assertEqual(sandbox("git", "commit", "--allow-empty", "-qm", "probe").returncode, 0)
            self.assertEqual(sandbox("langspan", "status").returncode == 0, name == "B")
