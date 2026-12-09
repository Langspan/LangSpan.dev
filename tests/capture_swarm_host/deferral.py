import contextlib
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[2]
BINARY = Path(sys.argv.pop(1)).resolve()
SCRIPT = ROOT / "scripts/capture-swarm-host.sh"


@contextlib.contextmanager
def coordinator(env, repo):
    with subprocess.Popen(["langspan", "daemon"], cwd=repo, env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as daemon:
        try:
            deadline = time.monotonic() + 30
            while subprocess.run(["langspan", "status", "--json"], cwd=repo, env=env,
                                 capture_output=True, timeout=5).returncode:
                if daemon.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("private coordinator did not start")
                time.sleep(0.05)
            yield
        finally:
            daemon.kill()


class CaptureHooks(unittest.TestCase):
    def check_recorder_contention(self, work, env):
        out = work / "contention"
        out.mkdir()
        command = [sys.executable, "-I", "-B", work / "record.py", out]
        hooks = out / "hooks.jsonl"
        marker = out / "recording-error.txt"
        payloads = [{"sequence": i} for i in range(2)]
        with contextlib.ExitStack() as children:
            processes = []
            with hooks.open("a") as held:
                fcntl.flock(held, fcntl.LOCK_EX)
                for payload in payloads:
                    process = children.enter_context(subprocess.Popen(
                        command, cwd=work, env=env, stdin=subprocess.PIPE, text=True))
                    processes.append(process)
                    process.stdin.write(json.dumps(payload))
                    process.stdin.close()
                time.sleep(0.25)
            for process in processes:
                self.assertEqual(process.wait(timeout=3), 0)
        self.assertCountEqual([json.loads(row) for row in hooks.read_text().splitlines()], payloads)
        names = (out / "hook-env-names.jsonl").read_text().splitlines()
        self.assertEqual(len(names), 2)
        for row in names:
            keys = json.loads(row)
            self.assertEqual(keys, sorted(set(keys)))
            self.assertTrue(env.keys() <= set(keys))
        self.assertFalse(marker.exists())

        with hooks.open("a") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            start = time.monotonic()
            result = subprocess.run(command, cwd=work, env=env, input="{}", text=True,
                                    capture_output=True, timeout=3)
            elapsed = time.monotonic() - start
        print(f"Held-lock recorder exited after {elapsed:.3f} s", flush=True)
        self.assertGreaterEqual(elapsed, 2)
        self.assertLess(elapsed, 3)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, "Could not record hook. Capture is incomplete.\n")
        self.assertTrue(marker.is_file())

    def test_capture_hooks_defer_to_the_private_coordinator(self):
        for vendor in ("cursor", "antigravity"):
            with self.subTest(vendor=vendor), tempfile.TemporaryDirectory(dir="/tmp") as directory:
                self.check_host(vendor, Path(directory).resolve())

    def check_host(self, vendor, work):
        home, repo, out, tools = (work / name for name in ("home", "repo", "out", "bin"))
        for path in (home, repo, out, tools):
            path.mkdir()
        for name, binary in (("langspan", BINARY), ("git", shutil.which("git")),
                             ("python3", sys.executable)):
            (tools / name).symlink_to(binary)
        env = dict(HOME=str(home), PATH=f"{tools}:/usr/bin:/bin", TMPDIR=str(work),
                   LANGSPAN_AUTOSTART="off", GIT_CONFIG_NOSYSTEM="1",
                   LANGSPAN_STATE_DIR=str(work / "capture"))
        owner = dict(env, LANGSPAN_STATE_DIR=str(work / "owner"))

        def run(*args, environment=env, payload=None):
            return subprocess.check_output(args, env=environment, cwd=repo, input=payload,
                                           text=True, timeout=15)

        def outcome(command, environment):
            return json.loads(run("langspan", command, "--json", environment=environment))["outcome"]

        run("git", "init", "--quiet", "--template=")
        run("langspan", "install", "--hosts", vendor, "--apply", environment=owner)
        if vendor == "cursor":
            project = user = ".cursor/hooks.json"
            fixture, table, user_table, event = "cursor-cli-2026.12.01-2cce722", "hooks", "hooks", "sessionStart"
        else:
            project, user = ".agents/hooks.json", ".gemini/config/hooks.json"
            fixture, table, user_table, event = "antigravity-1.5.14", "langspan-project", "langspan", "SessionStart"
        data = json.loads((ROOT / "fixtures" / fixture / "session-start.json").read_text())
        if vendor == "cursor":
            data.update(workspace_roots=[str(repo)], user_email="private@example.invalid")
            session = data["conversation_id"]
        else:
            data.update(cwd=str(repo), workspacePaths=[str(repo)])
            session = data["conversationId"]
        with coordinator(owner, repo), coordinator(env, repo):
            run("langspan", "hooks", "install", vendor, "--workspace", "capture-fixture",
                "--root", repo, "--apply")
            installed = json.loads((repo / project).read_text())[table]
            run("bash", "-c", 'source "$1"; shift; prepare_hooks "$@"', "prepare",
                SCRIPT, vendor, project, work, out, repo, "fixture")
            if vendor == "cursor":
                self.check_recorder_contention(work, env)
            before = outcome("events", owner)["events"]
            for path, group in ((home / user, user_table), (repo / project, table)):
                entries = json.loads(path.read_text())[group][event]
                for entry in entries:
                    run("sh", "-c", entry["command"], payload=json.dumps(data))
            new = outcome("events", owner)["events"][len(before):]
            if new:
                self.fail(f"{vendor}: fake owner received {new[0]['event']['type']}")
            self.assertEqual(outcome("status", owner)["state"]["sessions"], {})
            sessions = outcome("status", env)["state"]["sessions"]
            captured, = sessions.values()
            self.assertEqual(captured["workspace_id"], "capture-fixture")
            self.assertEqual(captured["session_id"].split(".w")[0], f"{vendor}.{session}")
            prepared = json.loads((repo / project).read_text())[table]
            self.assertEqual(installed.keys(), prepared.keys())
            for name, original in installed.items():
                with self.subTest(event=name):
                    handlers = prepared[name]
                    if "hooks" in original[0]:
                        self.assertEqual(len(handlers), 1)
                        self.assertEqual(original[0]["matcher"], handlers[0]["matcher"])
                        original, handlers = original[0]["hooks"], handlers[0]["hooks"]
                    real, recorder = handlers
                    self.assertEqual([real], original)
                    self.assertEqual(dict(recorder, command=real["command"]), real)
            if "user_email" in data:
                data["user_email"] = None
            self.assertEqual(json.loads((out / "hooks.jsonl").read_text()), data)
            names = json.loads((out / "hook-env-names.jsonl").read_text())
            self.assertIn("HOME", names)
            self.assertNotIn(str(home), names)
            run("sh", "-c", prepared[event][-1]["command"], payload="malformed")
            self.assertTrue((out / "recording-error.txt").exists())


if __name__ == "__main__":
    unittest.main()
