import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


def wait(label, read, predicate):
    deadline = time.monotonic() + 60
    while True:
        result = read()
        if predicate(result):
            return result
        if time.monotonic() >= deadline:
            raise AssertionError(f"{label}: {result}")
        time.sleep(0.1)


def exercise(base, inside):
    name = "inside-still" if inside else "outside"
    root = base / name
    root.mkdir()
    state = root / "state"
    work = root / "checkout"
    sockets = root / "t"
    sockets.mkdir()
    executable = base / "bin/langspan"
    env = dict(os.environ, LANGSPAN_STATE_DIR=str(state), TMUX_TMPDIR=str(sockets),
               PATH=f"{executable.parent}:{os.environ['PATH']}", PS1="swarm-demo$ ",
               LANGSPAN_AUTOSTART="off", TERM="xterm-256color", SHELL="/bin/sh")
    for key in ("TMUX", "TMUX_PANE", "LANGSPAN_SWARM", "CLAUDECODE", "LANGSPAN_NO_ANIMATION"):
        env.pop(key, None)

    def run(*args, check=True, cwd=root):
        return subprocess.run(args, cwd=cwd, env=env, text=True, capture_output=True,
                              timeout=12, check=check)

    def tmux(server, *args, **kwargs):
        return run("tmux", "-L", server, *args, **kwargs).stdout

    def key(*keys):
        tmux("recorder", "send-keys", "-t", "screen:", *keys)

    def screen():
        return tmux("recorder", "capture-pane", "-p", "-t", "screen:")

    def see(text):
        return wait(text, screen, lambda output: text in output)

    def events():
        return [r["event"] for r in json.loads(run(executable, "events", "--json", "--limit", "500").stdout)["outcome"]["events"]]

    config = root / "owner.conf"
    config.write_text("set -g @owner sentinel\nset -g status-right owner\nbind-key F8 display-message owner\n")

    def owner_snapshot():
        return [tmux("owner", *args) for args in
                (["show-options", "-g"], ["show-options", "-s"], ["show-options", "-gw"], ["list-keys"])] + [config.read_text()]

    run("git", "clone", "-q", base / "seed", work)
    run(executable, "hooks", "install", "claude-code", "--workspace", "demo", "--root", work, "--apply")
    daemon = subprocess.Popen([executable, "daemon"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait("coordinator ready", lambda: run(executable, "status", check=False).returncode, lambda rc: rc == 0)
        tmux("owner", "-f", str(config), "new-session", "-d", "-x", "160", "-y", "50", "-s", "owner", "-c", str(work), "/bin/sh", "-i")
        before = owner_snapshot()
        command = "tmux -L owner attach -t owner" if inside else "/bin/sh -i"
        cast = root / f"{name}.cast"
        tmux("recorder", "-f", "/dev/null", "new-session", "-d", "-s", "screen", "-x", "160", "-y", "50",
             "-c", str(work), "env", "-u", "TMUX", "-u", "TMUX_PANE", "asciinema", "rec",
             "-f", "asciicast-v2", "-c", command, str(cast))
        see("$")
        key("LANGSPAN_NO_ANIMATION=1 langspan live" if inside else "langspan live", "Enter")
        see("Start a swarm")
        key("n")
        see("Your settings")
        key("Enter")
        see("go to who's waiting")
        launch_file = next(state.glob("swarm/*/launch.json"))
        launch = json.loads(launch_file.read_text())
        assert bool(launch["tmux"]) == inside
        server = "owner" if inside else next(p.name for p in sockets.glob("tmux-*/langspan-*"))
        panes = tmux(server, "list-panes", "-t", launch["window_id"], "-F", "#{pane_id}").splitlines()
        assert len(panes) == 3
        control = launch["control_pane"]

        def focus(pane):
            def active():
                return tmux(server, "display-message", "-p", "-t", launch["window_id"], "#{pane_id}").strip()
            for _ in panes:
                current = active()
                if current == pane:
                    return
                key("C-b", "o")
                wait("next pane", active, lambda selected: selected != current)
            assert active() == pane

        def join_fixture():
            joined = {e["session_id"] for e in events() if e["type"] == "swarm_member_joined"}
            if len(joined) == 2:
                return "joined"
            for pane in (p for p in panes if p != control):
                dialog = tmux(server, "capture-pane", "-p", "-t", pane)
                if "Yes, I trust this folder" in dialog and "Enter to confirm" in dialog:
                    if "❯ No, exit" in dialog:
                        focus(pane)
                        key("Down")
                    elif "❯ Yes, I trust this folder" in dialog:
                        focus(pane)
                        key("Enter")
            return screen()
        wait("two real SessionStart hooks", join_fixture, lambda s: s == "joined")
        focus(control)
        see("● working")
        key("X")
        see("any other key keeps them")
        key("y")
        wait("swarm stopped", events, lambda rows: any(e["type"] == "swarm_stopped" for e in rows))
        wait("swarm window closed", lambda: tmux(server, "list-windows", "-a", "-F", "#{window_id}", check=False).splitlines(),
             lambda windows: launch["window_id"] not in windows)
        see("$")
        after = owner_snapshot()
        assert tmux("owner", "list-windows", "-F", "#{session_name} #{window_id}").strip() == "owner @0"
        for label, original, final in zip(("session options", "server options", "window options", "key bindings", "configuration"), before, after):
            (root / "before").write_text(original)
            (root / "after").write_text(final)
            diff = run("diff", "-u", "before", "after", check=False)
            assert diff.returncode == 0, f"owner {label}: {diff.stdout}"
            print(f"{name}: owner {label}, diff exit 0 ({len(original.encode())} bytes)", flush=True)
        key("exit", "Enter")
        wait("recorder exited", lambda: tmux("recorder", "list-sessions", check=False), lambda s: not s)
        if target := os.getenv("LANGSPAN_SWARM_EVIDENCE"):
            shutil.copyfile(cast, Path(target) / cast.name)
        checkpoints = iter(("Start a swarm", "Your settings", "● working", "any other key keeps them"))
        expected = next(checkpoints)
        prefix = root / "checkpoint.cast"
        with prefix.open("w") as partial:
            for line in cast.read_text().splitlines():
                partial.write(line + "\n")
                partial.flush()
                event = json.loads(line)
                if isinstance(event, list) and event[1] == "o":
                    rendered = run("asciinema", "convert", "-q", "-f", "txt", prefix, "-").stdout
                    if expected in rendered:
                        expected = next(checkpoints, None)
                        if expected is None:
                            break
        assert expected is None, f"{name} recording did not show {expected}"
    finally:
        run(executable, "swarm", "stop", cwd=work, check=False)
        recorder = tmux("recorder", "display-message", "-p", "-t", "screen:", "#{pane_pid}", check=False).strip()
        if recorder.isdecimal():
            run("kill", "-KILL", recorder, check=False)
        for server in ("recorder", "owner"):
            tmux(server, "kill-server", check=False)
        daemon.terminate()
        daemon.wait(timeout=10)


with tempfile.TemporaryDirectory(prefix="ls-swarm-", dir="/tmp") as directory:
    base = Path(directory).resolve()
    (base / "bin").mkdir()
    shutil.copy2(sys.argv[1], base / "bin/langspan")
    with (base / "bin/langspan").open("rb") as candidate:
        digest = hashlib.sha256()
        for chunk in iter(lambda: candidate.read(1 << 20), b""):
            digest.update(chunk)
        print("LangSpan binary SHA-256:", digest.hexdigest(), flush=True)
    seed = base / "seed"
    subprocess.run(["git", "init", "-q", "-b", "main", seed], check=True)
    subprocess.run(["git", "-C", seed, "-c", "user.name=Demo", "-c", "user.email=demo@example.invalid",
                    "commit", "-q", "--allow-empty", "-m", "Initial checkout"], check=True)
    for inside in (False, True):
        exercise(base, inside)
