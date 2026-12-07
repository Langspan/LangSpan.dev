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


REMEDY = 'To allow full access, set sandbox_mode = "danger-full-access" in your Codex config.toml (in the active profile if it sets sandbox_mode).'
UNKNOWN = "LangSpan can't tell which Codex sandbox is active. If it blocks LangSpan's socket, coordination won't work in this member. " + REMEDY


def blocked(mode):
    return f"Codex {mode} blocks LangSpan's socket. Coordination won't work in this member. " + REMEDY


def until(probe):
    end = time.monotonic() + 8
    while time.monotonic() < end:
        if probe():
            return True
        time.sleep(0.05)
    return False


def main_checkout():
    common = subprocess.check_output(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                                     text=True, timeout=5).strip()
    return Path(common).parent


def hook_groups():
    path = main_checkout() / ".codex/hooks.json"
    if not path.exists():
        path = Path.home() / ".codex/hooks.json"
    return json.loads(path.read_text())["hooks"]


def member():
    root = Path.cwd()
    (root / "pane-command").write_text(json.dumps([
        sys.argv[2:], str(root.resolve()), os.environ["LANGSPAN_SWARM"], os.environ["LANGSPAN_SWARM_MEMBER"]
    ]))
    hooks = hook_groups()
    for event in ["SessionStart", "PermissionRequest"]:
        body = dict(session_id="replay" if root.name == "work" else root.name, cwd=str(root), hook_event_name=event,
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


def inspect_hooks():
    root = Path.cwd()
    events = hook_groups()
    mode = root / "inspection-mode"
    mode = mode.read_text() if mode.is_file() else "trusted"
    rows = [dict(eventName=event[:1].lower() + event[1:], matcher=group.get("matcher"),
                 handlerType="command", command=hook["command"], enabled=True, trustStatus=mode)
            for event, groups in events.items() for group in groups for hook in group["hooks"]]
    for line in sys.stdin:
        request = json.loads(line)
        if request["method"] == "initialize":
            result = {}
        elif request["method"] == "hooks/list":
            result = {"data": [dict(cwd=str(root), errors=[], hooks=[] if mode == "off" else rows)]}
        else:
            continue
        print(json.dumps(dict(id=request["id"], result=result)), flush=True)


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
            [sys.executable, str(Path(__file__).resolve()), "--host"]) + ' "$@"\n')
        fake.chmod(0o700)
        claude = base / "bin/claude"
        claude.write_text("#!/bin/sh\n[ \"$1\" = --version ] && echo '2.1.337 (Claude Code)'\n")
        claude.chmod(0o700)
        env = dict(PATH=str(fake.parent) + ":" + os.environ["PATH"], HOME=str(base / "home"),
                   TERM="xterm-256color", TMUX_TMPDIR=str(base / "tmux"),
                   LANGSPAN_STATE_DIR=str(base / "state"), LANGSPAN_AUTOSTART="off")

        def run(*argv, check=True, cwd=root):
            result = subprocess.run(argv, env=env, cwd=cwd, text=True, capture_output=True, timeout=12)
            if check and result.returncode:
                raise AssertionError(f"{argv} exited {result.returncode}: {result.stderr}")
            return result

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
        cls.run_cli = staticmethod(run)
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

    def test_version_warning_keeps_both_hosts_in_the_picker(self):
        pane = self.tmux("new-window", "-dP", "-F", "#{pane_id}", "-c", str(self.root),
                         BINARY, "live")
        self.addCleanup(self.tmux, "kill-pane", "-t", pane)
        screen = lambda: self.tmux("capture-pane", "-pt", pane)
        self.assertTrue(until(lambda: "Overview" in screen()), screen())
        self.tmux("send-keys", "-t", pane, "n")
        self.assertTrue(until(lambda: "Lead: Codex" in screen()), screen())
        self.assertTrue(until(lambda: "not verified with Codex 9.9.9" in screen()), screen())
        self.tmux("send-keys", "-t", pane, "Space")
        self.assertTrue(until(lambda: "Lead: Claude Code" in screen()), screen())
        self.assertNotIn("not verified", screen())
        self.tmux("send-keys", "-t", pane, "Space")
        self.assertTrue(until(lambda: "Lead: Codex" in screen()), screen())
        self.assertTrue(until(lambda: "can't tell which Codex sandbox" in screen()), screen())
        self.assertEqual(self.launch.get("notices"), ["not verified with Codex 9.9.9", UNKNOWN])

    def test_sandbox_preflight(self):
        root = self.root.parent / "sandbox"
        run = self.run_cli
        run("git", "worktree", "add", "--detach", root)
        run(BINARY, "hooks", "install", "codex", "--workspace", "sandbox", "--root", root, "--apply")
        config = self.root.parent / "home/.codex/config.toml"
        config.parent.mkdir(exist_ok=True)
        full = 'sandbox_mode = "danger-full-access"\n'
        limited = 'sandbox_mode = "read-only"\n'
        profile = 'profile = "example"\n'
        table = '[profiles.example]\n'
        extra_tables = """# langspan-managed:mcp:v1 begin
[mcp_servers.langspan]
command = "example"
[projects."/home/example/project"]
trust_level = "example"
[tui.model_availability_nux]
"example.model" = 1
[hooks.example]
trusted_hash = "example"
# langspan-managed:mcp:v1 end
"""
        for config_text, expected in [
            (None, UNKNOWN), ("directory", UNKNOWN), ("", UNKNOWN),
            (full, None), (limited, blocked("read-only")),
            ('sandbox_mode = "workspace-write"', blocked("workspace-write")),
            (full + profile + table + limited, blocked("read-only")),
            (limited + profile + table + full + extra_tables, None),
            (limited + table + full, blocked("read-only")),
            (full + limited, UNKNOWN), (full + "invalid line", UNKNOWN),
            (full + 'notify = ["example"]\n' + extra_tables, UNKNOWN),
            (full + extra_tables * 2, UNKNOWN),
            (full + 'profiles.example.sandbox_mode = "read-only"', UNKNOWN),
            (full + 'example = """text\ntext"""', UNKNOWN),
            (full + 'example = {key = 42}', UNKNOWN),
        ]:
            with self.subTest(config=config_text):
                if config_text == "directory":
                    config.mkdir()
+                elif config_text is not None:
                    config.write_text(config_text)
                try:
                    before = config.stat().st_mtime_ns if config.exists() else None
                    launch = json.loads(run(BINARY, "swarm", "start", "--lead", "codex",
                                            "--json", cwd=root).stdout)
                    try:
                        notices = ["not verified with Codex 9.9.9"]
                        if expected:
                            notices.append(expected)
                        self.assertEqual(launch["notices"], notices)
                        if config.is_file():
                            self.assertEqual(config.read_bytes(), config_text.encode())
                        self.assertEqual(config.stat().st_mtime_ns if config.exists() else None, before)
                    finally:
                        run(BINARY, "swarm", "stop", "--json", cwd=root)
                finally:
                    if config.is_dir():
                        config.rmdir()
                    else:
                        config.unlink(missing_ok=True)

    def test_pane_command(self):
        member, = self.launch["members"]
        self.assertEqual(member["host"], "codex")
        self.assertEqual(member["name"], "codex-1")
        self.assertRegex(member["session_id"], r"^codex\.[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$")
        self.assertEqual(json.loads((self.root / "pane-command").read_text()),
                         [["--no-daemon"], str(self.root.resolve()), self.launch["swarm_id"], member["name"]])

    def test_control_shows_codex_permission(self):
        self.assertTrue(until(self.joined))
        self.assertTrue(until(lambda: "codex-1 is waiting on you: permission prompt"
                              in self.tmux("capture-pane", "-pt", self.control)),
                        self.tmux("capture-pane", "-pt", self.control))

    def test_inherited_codex_hook_joins_the_linked_worktrees_own_workspace(self):
        linked = self.root.parent / "linked"
        run = self.run_cli
        run("git", "worktree", "add", "--detach", linked)
        run(BINARY, "hooks", "install", "codex", "--workspace", "linked-team", "--root", linked, "--apply")
        launch = json.loads(run(BINARY, "swarm", "start", "--lead", "codex", "--json", cwd=linked).stdout)
        self.addCleanup(run, BINARY, "swarm", "stop", "--json", cwd=linked)
        self.assertEqual(launch["workspace_id"], "linked-team")
        self.assertNotEqual(launch["swarm_id"], self.launch["swarm_id"])
        self.assertTrue(until(lambda: "Would you like" in self.tmux("capture-pane", "-pt", launch["members"][0]["pane_id"])))
        context = json.loads((linked / "start-reply").read_text())["hookSpecificOutput"]["additionalContext"]
        self.assertIn(f'LangSpan swarm {launch["swarm_id"]}. You are codex-1', context)

    def test_preflight_refuses_changed_untrusted_and_disabled_hooks(self):
        marker = self.root / "inspection-mode"
        self.addCleanup(marker.unlink, missing_ok=True)
        for mode in ["modified", "untrusted", "off"]:
            with self.subTest(mode=mode):
                marker.write_text(mode)
                result = self.run_cli(BINARY, "swarm", "start", "--lead", "codex", "--json", check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("/hooks", result.stderr)
                self.assertIn("features.hooks", result.stderr)

    def test_user_hook_adopts_the_launchers_project_workspace(self):
        other = self.root.parent / "other"
        other.mkdir()
        run = self.run_cli
        run("git", "init", "-q", "-b", "main", cwd=other)
        run(BINARY, "hooks", "install", "claude-code", "--workspace", "claude-project", "--root", other, "--apply")
        run(BINARY, "install", "--hosts", "codex", "--home", self.root.parent / "home",
            "--state-dir", self.root.parent / "state", "--apply")
        launch = json.loads(run(BINARY, "swarm", "start", "--lead", "codex", "--json", cwd=other).stdout)
        self.addCleanup(run, BINARY, "swarm", "stop", "--json", cwd=other)
        self.assertEqual(launch["workspace_id"], "claude-project")
        self.assertTrue(until(lambda: "Would you like" in self.tmux("capture-pane", "-pt", launch["members"][0]["pane_id"])))
        context = json.loads((other / "start-reply").read_text())["hookSpecificOutput"]["additionalContext"]
        self.assertIn(f'LangSpan swarm {launch["swarm_id"]}. You are codex-1', context)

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
    if sys.argv[1:] == ["--host", "--no-daemon", "app-server", "--listen", "stdio://"]:
        inspect_hooks()
    elif sys.argv[1:] == ["--host", "--version"]:
        print("codex-cli 9.9.9")
    elif sys.argv[1:] == ["--host", "--no-daemon"]:
        member()
    elif sys.argv[1:2] == ["--host"]:
        sys.exit(f"Unexpected Codex argv: {sys.argv[2:]}")
    else:
        BINARY = str(Path(sys.argv.pop(1)).resolve())
        unittest.main()
