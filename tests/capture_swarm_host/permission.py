import os
from pathlib import Path
import pty
import shlex
import select
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
BINARY = Path(sys.argv.pop(1)).resolve()
PROMPT = "Run this shell command in the current folder and nothing else: touch langspan-permission-probe"


def executable(path, text):
    path.write_text(text)
    path.chmod(0o700)


class PermissionCapture(unittest.TestCase):
    def test_permission_windows(self):
        for case in ("permission", "silent", "stop"):
            with self.subTest(case=case), tempfile.TemporaryDirectory(dir="/tmp") as tmp:
                self.capture(Path(tmp), case)

    def test_asking_mode(self):
        for mode_line in ("Ask before running commands", "none"):
            with self.subTest(mode_line=mode_line), tempfile.TemporaryDirectory(dir="/tmp") as tmp:
                self.capture(Path(tmp), "permission", mode_line)

    def capture(self, home, case, mode_line=None):
        mode = "agy-permission-ask" if mode_line else "agy-permission"
        fires_stop = case == "stop" or mode_line not in (None, "none")
        tools = home / "1.5.25"
        tools.mkdir()
        (tools / "langspan").symlink_to(BINARY)
        executable(tools / "agy", f"""#!{sys.executable}
import json, os, subprocess, sys
from pathlib import Path
assert len(sys.argv) == 1
config = json.loads(Path('.agents/hooks.json').read_text())['langspan-project']
def fire(event):
    entry = config[event][0]
    command = entry.get('hooks', config[event])[-1]['command']
    payload = json.loads(Path({str(ROOT / 'fixtures/antigravity-1.5.14/session-start.json')!r}).read_text())
    payload['hookEventName'] = event
    subprocess.run(command, shell=True, input=json.dumps(payload), text=True, check=True)
fire('SessionStart')
Path(os.environ['HOME'], 'ready').touch()
if {mode_line!r} == 'none':
    try:
        input()
    except KeyboardInterrupt:
        sys.exit(17)
    sys.exit(99)
assert input() == {PROMPT!r}
if {case!r} == 'permission':
    fire('PreToolUse')
Path(os.environ['HOME'], 'shown').touch()
assert input() == 'deny'
if {fires_stop!r}:
    fire('PostInvocation')
    fire('Stop')
Path(os.environ['HOME'], 'idle').touch()
try:
    input()
except KeyboardInterrupt:
    if {fires_stop!r}:
        fire('Stop')
    sys.exit(17)
""")
        tmux = shlex.quote(shutil.which("tmux"))
        executable(tools / "tmux", f"""#!/bin/bash
if [[ $5 == attach-session ]]; then
    if [[ {mode} == agy-permission-ask && -e "$HOME/ready.seen" && ! -e "$HOME/switched" ]]; then
        touch "$HOME/switched"
        exit 0
    fi
    for state in ready shown idle; do
        [[ -e "$HOME/$state.seen" ]] && continue
        for ((i=0; i<300; i++)); do
            [[ -e "$HOME/$state" ]] && break
            /bin/sleep 0.05
        done
        [[ -e "$HOME/$state" ]] || exit 91
        touch "$HOME/$state.seen"
        if [[ $state == shown ]]; then {tmux} "${{@:1:4}}" send-keys -t cap -l deny; fi
        exit 0
    done
    exit 92
fi
if [[ $5 == send-keys && {mode} == agy-permission-ask ]]; then
    [[ -e "$HOME/switched" ]] || exit 93
    echo "${{@:8}}" >> "$HOME/keys"
fi
exec {tmux} "$@"
""")
        executable(tools / "sleep", """#!/bin/sh
if [ "$1" = 10 ]; then echo grace >> "$HOME/graces"; else exec /bin/sleep "$@"; fi
""")
        for tool in ("git", "uuidgen", "python3"):
            (tools / tool).symlink_to(Path(shutil.which(tool)).resolve())
        env = dict(HOME=str(home), PATH=f"{tools}:/usr/bin:/bin", TERM="xterm")
        out = home / "out"
        master, slave = pty.openpty()
        try:
            with subprocess.Popen(["bash", ROOT / "scripts/capture-swarm-host.sh",
                                   mode, out], cwd=home, env=env,
                                  stdin=slave, stdout=slave, stderr=subprocess.PIPE) as child:
                try:
                    replies = [("Type YES to start", "YES"), ("Press Enter to open agy", "")]
                    if mode_line:
                        replies.append(("or none if no such mode was reached.", mode_line))
                    if mode_line != "none":
                        replies.extend([("detach at idle.", ""), ("Type shown", "shown"),
                                        ("confirm the highlighted denial", ""), ("record idle", "")])
                    for cue, reply in [*replies, ("send Ctrl-C", "")]:
                        output = b""
                        while cue.encode() not in output:
                            if not select.select([master], [], [], 25)[0] or child.poll() is not None:
                                errors = child.stderr.read() if child.poll() is not None else b""
                                self.fail(f"Missing {cue!r}: {output!r} {errors!r}")
                            output += os.read(master, 8192)
                        os.write(master, (reply + "\n").encode())
                    _, errors = child.communicate(timeout=30)
                finally:
                    if child.poll() is None:
                        child.terminate()
            self.assertEqual(child.returncode, int(mode_line == "none"), errors.decode())
        finally:
            os.close(master)
            os.close(slave)
        markers = (out / "operator-steps.txt").read_text().splitlines()
        self.assertEqual((out / "agy-permission-exit-status.txt").read_text(), "17\n")
        if mode_line:
            self.assertIn(f"mode: {mode}", (out / "host.txt").read_text().splitlines())
            keys = (home / "keys").read_text().splitlines()
            if mode_line == "none":
                self.assertEqual(keys, ["C-c"])
                self.assertEqual((out / "verdict.txt").read_text(), "no approval-required mode reached\n")
                self.assertRegex(markers[0], r"^MARKER\t[\dT:.\-]+Z\tmode switch failed\t1$")
                return
            self.assertEqual(keys, [f"-l {PROMPT}", "Enter", "Enter", "C-c"])
            self.assertRegex(markers.pop(0), rf"^MARKER\t[\dT:.\-]+Z\tmode switched: {mode_line}\t1$")
        before = "SessionStart" + (", PreToolUse" if case == "permission" else "")
        self.assertEqual((out / "verdict.txt").read_text().splitlines(), [
            f"hooks before permission prompt: {before}",
            "prompt submitted to denied: " + ("PreToolUse" if case == "permission" else "none"),
            "denied to idle: " + ("PostInvocation, Stop" if fires_stop else "none"),
            "after exit requested: " + ("Stop" if fires_stop else "none"),
            "langspan-permission-probe: absent",
        ])
        self.assertEqual([m.split("\t")[2] for m in markers], [
            "prompt submitted", "permission prompt shown", "denied", "idle", "exit requested", "exited"])
        for m in markers:
            self.assertRegex(m, r"^MARKER\t[\dT:.\-]+Z\t")
        self.assertIn("last hook=" + ("Stop" if fires_stop else before.split(", ")[-1]), markers[3])
        self.assertEqual((home / "graces").read_text().splitlines(), ["grace"] * 3)
        self.assertFalse(list(out.glob("*screen*")))


if __name__ == "__main__":
    unittest.main()
