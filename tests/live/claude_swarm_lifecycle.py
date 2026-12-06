"""Record the slice 3 lifecycle with real Claude Code in a scratch checkout."""
import datetime
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds")


def line(path, record):
    with path.open("a") as stream:
        stream.write(json.dumps(dict(utc=now(), **record)) + "\n")


def hook(binary, evidence, args):
    body = sys.stdin.buffer.read()
    payload = json.loads(body)
    command = [binary, *args]
    result = subprocess.run(command, input=body, capture_output=True, timeout=30)
    line(evidence / "hooks.jsonl", dict(command=command, member=os.getenv("LANGSPAN_SWARM_MEMBER"),
         pane=os.getenv("TMUX_PANE"), event=payload.get("hook_event_name"), session=payload.get("session_id"),
         stdout=result.stdout.decode(), stderr=result.stderr.decode(), rc=result.returncode))
    sys.stdout.buffer.write(result.stdout)
    sys.stderr.buffer.write(result.stderr)
    return result.returncode


def exercise(binary, evidence, root):
    work = root / "work"
    work.mkdir()
    sockets = root / "t"
    sockets.mkdir()
    env = {k: os.environ[k] for k in ("HOME", "PATH", "USER", "LANG", "TMPDIR") if k in os.environ}
    env.update(LANGSPAN_STATE_DIR=str(root / "state"), TMUX_TMPDIR=str(sockets),
               LANGSPAN_AUTOSTART="off", ANTHROPIC_MODEL="haiku", TERM="xterm-256color",
               PATH=f"{binary.parent}:{env['PATH']}", SHELL="/bin/sh")
    journal = evidence / "terminal.jsonl"

    def run(*args, check=True, log=True):
        cmd = list(map(str, args))
        r = subprocess.run(cmd, env=env, cwd=work, capture_output=True, text=True, timeout=20)
        if log or (check and r.returncode):
            line(journal, dict(command=cmd, stdout=r.stdout, stderr=r.stderr, rc=r.returncode))
        if check:
            r.check_returncode()
        return r.stdout

    def wait(label, probe):
        until = time.monotonic() + 75
        while time.monotonic() < until:
            if value := probe():
                return value
            time.sleep(.5)
        raise AssertionError(f"timed out waiting for {label}")

    def events(log=False):
        cmd = [binary, "events", "--json", "--limit", "1000"]
        rows = json.loads(run(*cmd, log=False))["outcome"]["events"]
        if log:
            line(journal, dict(command=list(map(str, cmd)), swarm_events=[
                row for row in rows if row["event"]["type"].startswith("swarm_")]))
        return [row["event"] for row in rows]

    for cmd in (["claude", "--version"], ["tmux", "-V"], ["uname", "-smr"], ["git", "init", "-qb", "main"],
                ["git", "-c", "user.name=Demo", "-c", "user.email=demo@example.invalid",
                 "commit", "-q", "--allow-empty", "-m", "Fixture"]):
        run(*cmd)
    line(journal, dict(binary=str(binary), sha256=hashlib.sha256(binary.read_bytes()).hexdigest()))
    run(binary, "hooks", "install", "claude-code", "--workspace", "demo", "--root", work, "--apply")
    wrapper = root / "record-hook"
    wrapper.write_text("#!/bin/sh\nexec " + shlex.join([sys.executable, "-IB", str(Path(__file__).resolve()),
                       "--hook", str(binary), str(evidence)]) + ' "$@"\n')
    wrapper.chmod(0o700)
    settings = next(p for p in (work / ".claude").glob("settings*.json") if '"hooks"' in p.read_text())
    raw = settings.read_text()
    assert str(binary) in raw
    settings.write_text(raw.replace(str(binary), str(wrapper)))
    local = work / ".claude/settings.local.json"
    options = json.loads(local.read_text()) if local.exists() else {}
    options["permissions"] = {"allow": ["Bash(langspan swarm add *)", "Bash(langspan swarm end *)"]}
    local.write_text(json.dumps(options))

    daemon = subprocess.Popen([binary, "daemon"], cwd=work, env=env)
    sentinel = subprocess.Popen(["sleep", "900"], env=env)
    line(journal, dict(daemon=daemon.pid, sentinel=sentinel.pid))
    def tm(*args, **kw):
        return run("tmux", "-L", server, *args, **kw)

    def panes(log=True):
        return tm("list-panes", "-t", window, "-F", "#{pane_id} #{window_id} #{pane_pid} #{pane_dead}", log=log)

    def capture(pane, log=True):
        return tm("capture-pane", "-p", "-S", "-80", "-t", pane, log=log)

    def prompt(pane, text):
        tm("send-keys", "-t", pane, "-l", text)
        time.sleep(.35)
        tm("send-keys", "-t", pane, "Enter")

    def joined(count):
        def probe():
            for row in panes(False).splitlines():
                pane = row.split()[0]
                dialog = capture(pane, False)
                if "Enter to confirm" in dialog and "trust this folder" in dialog:
                    if "❯ No, exit" in dialog:
                        tm("send-keys", "-t", pane, "Down")
                    elif "❯ Yes, I trust this folder" in dialog:
                        tm("send-keys", "-t", pane, "Enter")
            return len([e for e in events() if e["type"] == "swarm_member_joined"]) == count
        wait(f"{count} native joins", probe)
        events(True)
        panes()

    def descendants():
        rows = run("ps", "-axo", "pid=,ppid=,pgid=,comm=", log=False).splitlines()
        tracked = {int(row.split()[2]) for row in panes(False).splitlines()}
        for _ in range(len(rows)):
            previous = len(tracked)
            tracked.update(int(row.split()[0]) for row in rows if int(row.split()[1]) in tracked)
            if len(tracked) == previous:
                return tracked

    try:
        wait("daemon", lambda: run(binary, "status", check=False, log=False))
        launch = json.loads(run(binary, "swarm", "start", "--lead", "claude-code", "--json"))
        server, window = launch["socket"], launch["window_id"]
        tm("resize-window", "-t", window, "-x", "240", "-y", "70")
        lead, = launch["members"]
        pane, session = lead["pane_id"], lead["session_id"]
        joined(1)
        for n in range(1, 5):
            prompt(pane, f"Run exactly: langspan swarm add --session {session} --host claude-code --request-id q8-add-{n}. Omit the final period. Quote output only.")
            if n < 4:
                joined(n + 1)
            else:
                wait("cap refusal on lead screen", lambda: "swarm_full" in capture(pane, False) or
                     "four live" in capture(pane, False).lower())
            capture(pane)
        worker = next(e for e in events() if e["type"] == "swarm_member_started" and e["member"] != lead["name"])
        worker_pane = worker["pane"]["pane_id"]
        tracked = descendants()
        capture(worker_pane)
        hook_log = evidence / "hooks.jsonl"
        first_new_hook = len(hook_log.read_text().splitlines())
        tm("kill-pane", "-t", worker_pane)
        def exits():
            return [e for e in events() if e["type"] == "swarm_member_exited" and e["member"] == worker["member"]]
        wait("member exit", exits)
        before = panes()
        prompt(pane, f"Run exactly: langspan swarm end --session {session} --request-id q8-end")
        wait("lead End", lambda: any(e["type"] == "swarm_ended" for e in events()))
        capture(pane)
        assert before == panes()
        assert len(exits()) == 1
        prompts = [h for h in map(json.loads, hook_log.read_text().splitlines()[first_new_hook:])
                   if h["member"] == lead["name"] and h["event"] == "UserPromptSubmit"
                   and h["command"][-2:] != ["--mode", "between-steps"]]
        assert len(prompts) == 1 and prompts[0]["stdout"].count(worker["member"] + " left") == 1
        tracked.update(descendants())
        ids = ",".join(map(str, sorted(tracked | {sentinel.pid})))
        run("ps", "-p", ids, "-o", "pid,ppid,pgid,comm")
        try:
            run(binary, "swarm", "stop", launch["swarm_id"])
        finally:
            after = run("ps", "-p", ids, "-o", "pid=,ppid=,pgid=,comm=")
            remaining = tm("list-panes", "-a", check=False)
        assert {int(row.split()[0]) for row in after.splitlines()} == {sentinel.pid}
        assert not remaining
        events(True)
    finally:
        try:
            if "launch" in locals():
                for row in tm("list-panes", "-a", "-F", "#{pane_id}", check=False, log=False).splitlines():
                    capture(row.split()[0])
        finally:
            try:
                events(True)
            finally:
                for sock in sockets.glob("tmux-*/*"):
                    run("tmux", "-S", sock, "kill-server", check=False)
                for process in (sentinel, daemon):
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)


if __name__ == "__main__":
    if sys.argv[1] == "--hook":
        sys.exit(hook(sys.argv[2], Path(sys.argv[3]), sys.argv[4:]))
    evidence = Path(sys.argv[2]).resolve()
    evidence.mkdir(exist_ok=False)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="q8-") as directory:
        try:
            exercise(Path(sys.argv[1]).resolve(), evidence, Path(directory).resolve())
        except Exception as error:
            line(evidence / "terminal.jsonl", dict(failure=repr(error)))
            raise
