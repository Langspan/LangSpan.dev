"""Replay a Codex permission hook in the swarm's tmux UI. Pass the candidate binary."""

import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time
import unittest


def until(probe):
    end = time.monotonic() + 8
    while time.monotonic() < end:
        if probe():
            return True
        time.sleep(0.05)
    return False


def member():
    root = Path.cwd()
    hooks = json.loads((root / ".codex/hooks.json").read_text())["hooks"]
    for event in ["SessionStart", "PermissionRequest"]:
        body = dict(session_id="replay", cwd=str(root), hook_event_name=event,
                    source="startup", tool_name="Bash", tool_input={"command": "pwd"})
        for group in hooks.get(event, []):
            for hook in group["hooks"]:
                output = subprocess.run(hook["command"], shell=True, input=json.dumps(body),
                                        text=True, capture_output=True, check=True, timeout=6)
                if event == "SessionStart":
                    (root / "start-reply").write_text(output.stdout)
                if event == "PermissionRequest" and output.stdout.strip() not in ("", "{}"):
                    raise ValueError("The observer must leave the host's approval decision to the owner")
    print("Would you like to run the following command?", flush=True)
    input()


class Wait(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory(prefix="cw-", dir="/tmp")
        cls.addClassCleanup(tmp.cleanup)
        base = Path(tmp.name).resolve()
        root = base / "work"
        root.mkdir()
        (base / "bin").mkdir()
        (base / "home").mkdir()
        (base / "tmux").mkdir()
        fake = base / "bin/codex"
        fake.write_text("#!/bin/sh\nexec " + shlex.join(
            [sys.executable, str(Path(__file__).resolve()), "--member"]) + "\n")
        fake.chmod(0o700)
        env = dict(PATH=str(fake.parent) + ":" + os.environ["PATH"], HOME=str(base / "home"),
                   TERM="xterm-256color", TMUX_TMPDIR=str(base / "tmux"),
                   LANGSPAN_STATE_DIR=str(base / "state"), LANGSPAN_AUTOSTART="off")

        def run(*argv, check=True):
            return subprocess.run(argv, env=env, cwd=root, check=check, text=True,
                                  capture_output=True, timeout=12)

        run("git", "init", "-q", "-b", "main")
        run("git", "-c", "user.name=Replay", "-c", "user.email=replay@example.test",
            "commit", "-qm", "fixture", "--allow-empty")
        daemon = subprocess.Popen([BINARY, "daemon"], env=env, cwd=root)
        cls.addClassCleanup(daemon.wait, 5)
        cls.addClassCleanup(daemon.terminate)
        assert until(lambda: run(BINARY, "status", check=False).returncode == 0)
        run(BINARY, "hooks", "install", "codex", "--workspace", "replay", "--root", root, "--apply")
        start = run(BINARY, "swarm", "start", "--lead", "codex", "--json")
        launch = json.loads(start.stdout)
        cls.control = launch["control_pane"]
        cls.target = launch["members"][0]["pane_id"]
        cls.window = launch["window_id"]

        def tmux(*args):
            return run("tmux", "-L", launch["socket"], *args).stdout.strip()

        cls.tmux = staticmethod(tmux)
        cls.addClassCleanup(tmux, "kill-server")
        cls.launch = launch
        cls.root = root
        tmux("resize-window", "-t", cls.window, "-x", "180", "-y", "55")
        assert until(lambda: "Would you like" in tmux("capture-pane", "-pt", cls.target))
        def joined():
            events = json.loads(run(BINARY, "events", "--json").stdout)["outcome"]["events"]
            return any(row["event"].get("to") == "codex.replay"
                       and row["event"]["type"] == "swarm_member_rebound" for row in events)
        cls.joined = staticmethod(joined)

    def test_codex_project_joins_in_its_registered_workspace_and_receives_the_brief(self):
        self.assertEqual(self.launch["workspace_id"], "replay")
        self.assertTrue(until(self.joined), "The installed Codex hook must join its reservation")
        context = json.loads((self.root / "start-reply").read_text())["hookSpecificOutput"]["additionalContext"]
        self.assertIn(f'LangSpan swarm {self.launch["swarm_id"]}. You are codex-1', context)

    def test_control_shows_codex_permission(self):
        self.assertTrue(until(self.joined))
        self.assertTrue(until(lambda: "codex-1 is waiting on you: permission prompt"
                              in self.tmux("capture-pane", "-pt", self.control)),
                        self.tmux("capture-pane", "-pt", self.control))

    def test_w_focuses_codex_permission(self):
        self.assertTrue(until(self.joined))
        until(lambda: "codex-1 is waiting on you: permission prompt"
              in self.tmux("capture-pane", "-pt", self.control))
        self.tmux("select-pane", "-t", self.control)
        self.tmux("send-keys", "-t", self.control, "w")
        active = lambda: self.tmux("display-message", "-pt", self.window, "#{pane_id}")
        self.assertTrue(until(lambda: active() == self.target),
                        f"w left {active()} active, expected {self.target}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--member"]:
        member()
    else:
        BINARY = str(Path(sys.argv.pop(1)).resolve())
        unittest.main()
