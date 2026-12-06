"""Record the slice 3 lifecycle with real Claude Code in a scratch checkout."""
import datetime
import hashlib
import json
import os
from pathlib import Path
import shlex
import signal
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
    submitted = (payload.get("hook_event_name") == "UserPromptSubmit"
                 and not any(args[i:i + 2] == ["--mode", "between-steps"] for i in range(len(args))))
    prompt_hash = hashlib.sha256(payload["prompt"].encode()).hexdigest() if submitted else None
    command = [binary, *args]
    result = subprocess.run(command, input=body, capture_output=True, timeout=30)
    line(evidence / "hooks.jsonl", dict(command=command, member=os.getenv("LANGSPAN_SWARM_MEMBER"),
         pane=os.getenv("TMUX_PANE"), submitted_prompt_sha256=prompt_hash, event=payload.get("hook_event_name"), session=payload.get("session_id"),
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
    server = "q8-owner"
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

    groups = set()
    def processes(stage, roots=()):
        cmd = ["ps", "-axww", "-o", "pid=,ppid=,pgid=,stat=,command="]
        rows = run(*cmd, log=False).splitlines()
        parsed = [(tuple(map(int, row.split(None, 3)[:3])), row) for row in rows]
        tracked = set(roots)
        while children := {pid for (pid, parent, _), _row in parsed if parent in tracked} - tracked:
            tracked.update(children)
        groups.update(group for (pid, _, group), _row in parsed if pid in tracked)
        selected = [(pid, row) for (pid, _, group), row in parsed if group in groups or pid == sentinel]
        line(journal, dict(stage=stage, command=cmd, pgids=sorted(groups), sentinel=sentinel,
                           stdout="".join(row + "\n" for _, row in selected), rc=0))
        return {pid for pid, _ in selected}

    def pane_pids():
        return [int(row.split()[2]) for row in panes().splitlines()]

    try:
        wait("daemon", lambda: run(binary, "status", check=False, log=False))
        owner_pane, owner_window, sentinel_pid = tm(
            "-f", "/dev/null", "new-session", "-d", "-s", "owner", "-x", "240", "-y", "70",
            "-P", "-F", "#{pane_id} #{window_id} #{pane_pid}", "exec sleep 900").split()
        sentinel = int(sentinel_pid)
        env["TMUX"] = tm("display-message", "-p", "-t", owner_pane, "#{socket_path},#{pid},0").strip()
        env["TMUX_PANE"] = owner_pane
        line(journal, dict(daemon=daemon.pid, sentinel=sentinel, pane=owner_pane, window=owner_window))
        launch = json.loads(run(binary, "swarm", "start", "--lead", "claude-code", "--json"))
        window = launch["window_id"]
        assert launch["inside_tmux"] and window != owner_window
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
        processes("before pane close", pane_pids())
        capture(worker_pane)
        hook_log = evidence / "hooks.jsonl"
        tm("kill-pane", "-t", worker_pane)
        def exits():
            return [e for e in events() if e["type"] == "swarm_member_exited" and e["member"] == worker["member"]]
        wait("member exit", exits)
        before = panes()
        end_prompt = f"Run exactly: langspan swarm end --session {session} --request-id q8-end"
        prompt(pane, end_prompt)
        wait("lead End", lambda: any(e["type"] == "swarm_ended" for e in events()))
        capture(pane)
        assert before == panes()
        assert len(exits()) == 1
        prompts = [h for h in map(json.loads, hook_log.read_text().splitlines())
                   if h["member"] == lead["name"] and h["pane"] == pane
                   and "claude-code." + h["session"] == session and h["event"] == "UserPromptSubmit"
                   and h["submitted_prompt_sha256"] == hashlib.sha256(end_prompt.encode()).hexdigest()]
        assert len(prompts) == 1 and prompts[0]["stdout"].count(worker["member"] + " left") == 1
        control = int(tm("display-message", "-p", "-t", launch["control_pane"], "#{pane_pid}"))
        line(journal, dict(stage="control before Stop", pane=launch["control_pane"], pid=control, pgid=os.getpgid(control)))
        before_stop = processes("before Stop", pane_pids())
        assert sentinel in before_stop
        try:
            run(binary, "swarm", "stop", launch["swarm_id"])
        finally:
            after = processes("after Stop")
            agents_gone = after - {control} == {sentinel}
            line(journal, dict(stage="immediate Stop check", passed=agents_gone))
            listing = ("list-panes", "-a", "-F", "#{pane_id} #{window_id} #{pane_pid} #{pane_dead}")
            remaining = tm(*listing).splitlines()
            assert remaining == [f"{owner_pane} {owner_window} {sentinel} 0"], remaining
            deadline = time.monotonic() + 5
            while True:
                try:
                    os.kill(control, 0)
                except ProcessLookupError:
                    line(journal, dict(stage="control exit observed", pid=control))
                    break
                left = deadline - time.monotonic()
                if left <= 0:
                    run("ps", "-ww", "-p", control, "-o", "pid=,pgid=,stat=,etime=,command=", check=False)
                    tm(*listing)
                    raise AssertionError("control view still alive five seconds after its pane closed")
                time.sleep(min(.1, left))
        assert agents_gone, "agent process survived Stop or sentinel lost"
        assert tm(*listing).splitlines() == remaining
        assert any(e["type"] == "swarm_stopped" for e in events())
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
                for group in groups:
                    try:
                        os.killpg(group, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                for process in (daemon,):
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
