import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

from arms import arm
from campaign import Campaign
from test_campaign import ROLES, write_receipts
from checkpoint import attempts, coordinator_events, enroll, host_settings, prompt, slot_conditions


class CheckpointTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp_path = Path(directory.name)

    def test_rehearse_two_pairs_with_one_repair_per_slot(self):
        book = Campaign.create(self.tmp_path, "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "2"*40)
        fixture = Path(__file__).resolve().parents[1] / "testdata/codex/session.jsonl"
        usage = json.loads(fixture.read_text().splitlines()[-1])["usage"]
        calls = []
        resets = []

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
            evidence = self.tmp_path / f"slot-{row['slot']:02d}"
            evidence.mkdir()
            with arm(name, os.environ.get("LANGSPAN_BENCH_LANGSPAN")) as (repo, env, receipt):
                host = Path(env["CODEX_HOME"])
                host.mkdir(exist_ok=True)
                config = host / "config.toml"
                installed = config.read_text() if config.exists() else ""
                config.write_text(host_settings(repo, env, evidence) + installed)
                binary = Path(os.environ["LANGSPAN_BENCH_LANGSPAN"])
                with binary.open("rb") as source:
                    digest = hashlib.file_digest(source, "sha256").hexdigest()
                version = subprocess.check_output(["codex", "--version"], cwd=repo, env=env, text=True).strip()
                freeze = book.status()
                receipt["conditions"] = slot_conditions(host, freeze, freeze["harness"], digest, version, receipt)
                result = attempts(row, repo, env, evidence, book, stub)
                if name == "B":
                    coordinator_events(repo, env, evidence / "events.jsonl")
                    self.assertGreater((evidence / "events.jsonl").stat().st_size, 0)
            resets.append(receipt["isolation"])
            self.assertTrue(result == "failed" and receipt["reset"])
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[0], (prompt(bundle), 1200, None))
            self.assertEqual(calls[1][1:], (600, "lead"))
            self.assertIn(bundle + "2", calls[1][0])
            for phase in ("first", "repair"):
                self.assertFalse(json.loads((evidence / (phase + ".json")).read_text())["combined"])
                self.assertGreater((evidence / (phase + ".bundle")).stat().st_size, 0)
            self.assertEqual(book.status()["slots"][-1]["repair"], 155505)
            write_receipts(book, row, {r: 155505 * (2 if r == "lead" else 1) for r in ROLES},
                     dict(first=4 * 155505, repair=155505, evaluation=0, rescue=0), receipt)
            book.close(row["slot"], result, 5 * 155505, "fixture")
        status = book.status()
        self.assertEqual(status["spent"], 20 * 155505)
        self.assertEqual(status["projected"], 17_105_550)
        self.assertEqual(status["checkpoint"], "stop")
        self.assertEqual(status["reasons"], ["insufficient allowance for remaining pairs and in-flight margin"])
        with self.assertRaisesRegex(ValueError, "in-flight margin"):
            book.start()
        print(json.dumps(dict(rehearsal="recorded usage, no agents", resets=resets,
                              slots=[{k: row[k] for k in ("slot", "arm", "first", "repair", "evaluation", "tokens")}
                                     for row in status["slots"]],
                              **{k: status[k] for k in ("checkpoint", "spent", "remaining", "pair_estimate",
                                                         "projected", "reasons")}), indent=2))

    def test_freeze_without_provider_cap_still_checks_harness(self):
        Campaign.create(self.tmp_path, "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "2" * 40)
        (self.tmp_path / "freeze.json").write_text(json.dumps({"harness": "3" * 40}))
        with self.assertRaisesRegex(ValueError, "harness differs from the campaign ledger"):
            enroll(self.tmp_path, None, None, "")

    def test_single_account_entry_cannot_admit_an_isolated_slot(self):
        book = Campaign.create(self.tmp_path, "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "2" * 40)
        (self.tmp_path / "freeze.json").write_text(json.dumps(book.status()))
        with self.assertRaisesRegex(ValueError, "isolated.py"):
            enroll(self.tmp_path, None, None, "")
        self.assertEqual(book.status()["slots"], [])

    def test_interrupted_repair_cannot_reuse_the_first_terminal_receipt(self):
        book = Campaign.create(self.tmp_path, "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "2" * 40)
        row = book.start()
        evidence = self.tmp_path / "slot-01"
        evidence.mkdir()
        def execute(repo, env, text, seconds, log, lead):
            if lead:
                return None
            log.write_text(json.dumps({"type": "thread.started", "thread_id": "lead"}))
            sessions = Path(env["CODEX_HOME"]) / "sessions"
            sessions.mkdir(parents=True)
            for name in ROLES:
                events = [{"type": "session_meta", "payload": {"id": name}},
                          {"type": "turn_context", "payload": {"model": "gpt-6.2-sol", "effort": "medium"}},
                          {"type": "event_msg", "payload": {"type": "token_count", "info": {
                              "total_token_usage": {"input_tokens": 11, "cached_input_tokens": 6, "output_tokens": 2}}}},
                          {"type": "event_msg", "payload": {"type": "task_complete"}}]
                (sessions / (name + ".jsonl")).write_text("\n".join(map(json.dumps, events)))
            return 0
        with arm("A") as (repo, env, setup):
            self.assertEqual(attempts(row, repo, env, evidence, book, execute), "interrupted")
        self.assertEqual(book.status()["spent"], 52)
        self.assertFalse(book.status()["slots"][0]["threads"]["lead"]["complete"])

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
