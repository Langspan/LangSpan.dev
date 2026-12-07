import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
from types import SimpleNamespace
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from campaign import Campaign
from isolated import accept_evidence, dispatch, launch, protected_paths
from participant import check, denied, Journal, user_processes
from receipts import CANDIDATE


def interrupted_worker(surviving=False):
    import checkpoint
    import participant
    message = json.load(sys.stdin)
    def interrupted(repo, env, text, seconds, log, lead):
        sessions = Path(env["CODEX_HOME"]) / "sessions"
        sessions.mkdir()
        fixture = Path(__file__).with_name("rollout-usage.jsonl").read_text()
        context = {"type": "turn_context", "payload": {"model": CANDIDATE["model"], "effort": CANDIDATE["effort"]}}
        (sessions / "lead.jsonl").write_text(fixture + json.dumps(context) + "\n")
        return None
    attempts = checkpoint.attempts
    pins = (message["freeze"]["harness"], CANDIDATE["binary_sha256"], CANDIDATE["host_version"])
    with patch.object(participant, "check", return_value=(Path(os.devnull), pins)), \
         patch.object(participant, "user_processes", side_effect=[set(), {1234} if surviving else set()]), \
         patch.object(checkpoint, "attempts", lambda *args: attempts(*args, execute=interrupted)):
        participant.worker("slot", message, Path(os.devnull), os.defpath)


class IsolationTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.book = Campaign.create(self.root / "private", CANDIDATE["candidate"], "2" * 40)
        self.out = self.book.path.parent / "slot-01"

    def test_probe_checks_existing_owner_paths_and_requires_permission_denied(self):
        staging = self.root / "staging"
        with self.assertRaises(FileNotFoundError):
            protected_paths(self.book, self.root, staging)
        staging.mkdir()
        paths = protected_paths(self.book, self.root, staging)
        self.assertEqual(paths, [str(p.resolve()) for p in (self.root, staging, self.book.path.parent, self.book.path)])
        with self.assertRaises(ValueError):
            denied(paths)
        self.book.path.parent.chmod(0)
        try:
            denied(paths[2:])
        finally:
            self.book.path.parent.chmod(0o700)

    def test_dispatch_exposes_only_one_request_and_leaves_the_terminal_available(self):
        directory = self.root / "dispatch"
        directory.mkdir()
        request = directory / "request.json"
        def run(command, **options):
            self.assertEqual(command[-2:], ["/Library/Crew1325/participant", "probe"])
            self.assertNotIn("input", options)
            self.assertNotIn("stdin", options)
            self.assertEqual(json.loads(request.read_text()), {"protected": ["example"]})
            with self.assertRaises(BlockingIOError):
                dispatch("slot", {}, None, directory, run)
        dispatch("probe", {"protected": ["example"]}, None, directory, run)
        self.assertFalse(request.exists())

    def test_installed_helper_requires_one_fixed_action(self):
        helper = Path(__file__).with_name("participant.sh")
        for arguments in ([], ["command"], ["probe", "extra"]):
            result = subprocess.run(["/bin/sh", helper, *arguments], capture_output=True, timeout=3)
            self.assertEqual(result.returncode, 64, result.stderr)

    def test_operator_requires_the_same_installed_checkout_as_the_participant(self):
        script = self.root / "isolated.py"
        script.write_bytes(Path(__file__).with_name("isolated.py").read_bytes())
        result = subprocess.run([sys.executable, "-B", script, "probe", self.root / "absent"],
                                env=dict(os.environ, PYTHONPATH=str(Path(__file__).parent)),
                                capture_output=True, text=True, timeout=5)
        self.assertIn("run the operator from the installed harness", result.stderr)

    def test_probe_refuses_inherited_admin_group_even_for_a_standard_user(self):
        user = SimpleNamespace(pw_name="crew1325", pw_uid=os.getuid(), pw_gid=os.getgid(), pw_dir=str(Path.home()))
        with patch("participant.pwd.getpwnam", return_value=user), \
             patch("participant.grp.getgrnam", return_value=SimpleNamespace(gr_gid=80)), \
             patch("participant.os.getgrouplist", return_value=[20]), patch("participant.os.getgroups", return_value=[80]):
            with self.assertRaisesRegex(ValueError, "Standard trial account"):
                check({}, Path(os.devnull))

    def test_interrupted_participant_returns_usage_without_opening_private_ledger(self):
        self.out.mkdir()
        row = self.book.start()
        spool = self.root / "worker"
        spool.mkdir()
        Journal(spool).observe(1, "first", {"lead": dict(input=17, cached_input=6, output=4, complete=False)})
        (spool / "outcome.json").write_text(json.dumps({"status": "interrupted"}))
        archive = self.root / "evidence.tar"
        with tarfile.open(archive, "w") as bundle:
            for path in spool.iterdir():
                bundle.add(path, arcname=path.name)
        status = accept_evidence(self.book, row, self.out, archive)
        self.book.close(1, status, None, "missing worker rollouts")
        self.assertEqual(self.book.status()["spent"], 21)
        with self.assertRaisesRegex(ValueError, "unreconciled"):
            self.book.start()

    def test_operator_probes_before_admitting_and_keeps_failed_launch(self):
        calls = []
        freeze = dict(CANDIDATE, harness="2" * 40)
        directory = self.book.path.parent
        (directory / "freeze.json").write_text(json.dumps(freeze))
        def peer(action, message, output):
            calls.append(action)
            if action == "slot":
                self.assertEqual(message["row"], {"slot": 1, "arm": "A", "bundle": "I"})
                raise RuntimeError("worker unavailable")
            self.assertEqual(len(self.book.status()["slots"]), 0)
            if len(calls) == 1:
                raise ValueError("staging readable")
        with self.assertRaisesRegex(ValueError, "staging readable"):
            launch(directory, self.root, True, peer)
        self.assertEqual(self.book.status()["slots"], [])
        with self.assertRaisesRegex(RuntimeError, "worker unavailable"):
            launch(directory, self.root, True, peer)
        self.assertEqual(calls, ["probe", "probe", "slot"])
        row, = self.book.status()["slots"]
        self.assertEqual((row["status"], row["settled"]), ("interrupted", False))

    def test_operator_imports_the_participant_subprocess_rollouts_and_reset(self):
        freeze = dict(CANDIDATE, harness="2" * 40)
        directory = self.book.path.parent
        (directory / "freeze.json").write_text(json.dumps(freeze))
        def peer(action, message, output):
            if action == "slot":
                subprocess.run([sys.executable, "-B", "-c", "from test_isolation import interrupted_worker; interrupted_worker()"],
                               cwd=Path(__file__).parent, input=json.dumps(message).encode(), stdout=output,
                               check=True, timeout=40)
        launch(directory, self.root, True, peer)
        row, = self.book.status()["slots"]
        self.assertEqual((row["status"], row["tokens"], row["settled"]), ("interrupted", 107898, False))
        self.assertTrue(json.loads((self.out / "setup.json").read_text())["reset"])
        self.assertTrue((self.out / "first-sessions/lead.jsonl").is_file())
        self.assertTrue((self.out / "first.bundle").is_file())
        with self.assertRaisesRegex(ValueError, "unreconciled"):
            self.book.start()

    def test_surviving_process_receipt_and_cost_survive_a_failed_handoff(self):
        directory = self.book.path.parent
        (directory / "freeze.json").write_text(json.dumps(dict(CANDIDATE, harness="2" * 40)))
        def peer(action, message, output):
            if action == "slot":
                subprocess.run([sys.executable, "-B", "-c", "from test_isolation import interrupted_worker; interrupted_worker(True)"],
                               cwd=Path(__file__).parent, input=json.dumps(message).encode(), stdout=output,
                               stderr=subprocess.PIPE, check=True, timeout=40)
        with self.assertRaises(subprocess.CalledProcessError):
            launch(directory, self.root, True, peer)
        setup = json.loads((self.out / "setup.json").read_text())
        self.assertFalse(setup["reset"])
        self.assertFalse(setup["isolation"]["processes"])
        self.assertEqual(self.book.status()["spent"], 107898)

    def test_evidence_cannot_write_outside_slot_or_install_links(self):
        self.out.mkdir()
        row = self.book.start()
        for name, kind in [("../crew-1325.sqlite3", tarfile.REGTYPE), ("setup.json", tarfile.SYMTYPE)]:
            with self.subTest(name=name):
                archive = self.root / "bad.tar"
                with tarfile.open(archive, "w") as bundle:
                    entry = tarfile.TarInfo(name)
                    entry.type = kind
                    entry.linkname = str(self.book.path) if entry.issym() else ""
                    bundle.addfile(entry, io.BytesIO(b""))
                with self.assertRaises(ValueError):
                    accept_evidence(self.book, row, self.out, archive)
                self.assertEqual(list(self.out.iterdir()), [])
                self.assertEqual(len(self.book.status()["slots"]), 1)

    def test_process_reset_sees_a_detached_child_outside_slot_paths(self):
        before = user_processes()
        with subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"], cwd="/",
                              env={}, start_new_session=True) as child:
            try:
                self.assertIn(child.pid, user_processes() - before)
            finally:
                child.terminate()
        self.assertNotIn(child.pid, user_processes())
