"""Independent observer of delivery when hook stdout is unwritable, issue #1015."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def run(binary):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        state, reader, peer = root / "state", root / "reader", root / "peer"
        state.mkdir(mode=0o700)
        (reader / "src").mkdir(parents=True)
        original = "pub fn parse_config(text: &str) -> usize { text.len() }\n"
        (reader / "src/config.rs").write_text(original)
        (reader / "src/main.rs").write_text('mod config; fn main() { let _ = config::parse_config("a"); }\n')
        (reader / "src/report.rs").write_text("pub fn report() -> usize { 0 }\n")
        def git(*args):
            subprocess.run(["git","-C",reader,"-c","user.name=Fixture","-c","user.email=fixture@localhost",
                            *args], check=True, capture_output=True)
        git("init","-q","-b","main")
        git("add",".")
        git("commit","-qm","fixture")
        git("worktree","add","-q","-b","peer",str(peer))
        env = {**os.environ, "LANGSPAN_AUTOSTART":"off", "LANGSPAN_TEST_SCAN_EVERY_MS":"200",
               "LANGSPAN_TEST_STANDING_BUDGET_MS":"4000"}
        def cli(*args):
            out = subprocess.run([binary,"--state-dir",state,*args],cwd=root,env=env,capture_output=True,timeout=12)
            if out.returncode:
                raise RuntimeError("cli_" + args[0])
            return out.stdout
        def poll(label, predicate):
            deadline = time.monotonic() + 35
            while time.monotonic() < deadline:
                try:
                    if predicate():
                        return
                except (RuntimeError, KeyError, ValueError):
                    pass
                time.sleep(0.1)
            raise RuntimeError("deadline_" + label)
        def hook(workspace, directory, event, target=subprocess.PIPE):
            event["cwd"] = str(directory)
            return subprocess.run([binary,"hook","claude-code","--state-dir",state,"--workspace",workspace,
                                   "--root",directory,"--budget-ms","4000"], cwd=directory,env=env,
                                  input=json.dumps(event).encode(),stdout=target,stderr=subprocess.DEVNULL,timeout=12)
        def prompt(session, target=subprocess.PIPE):
            return hook("app",reader,dict(session_id=session,hook_event_name="UserPromptSubmit",prompt="continue"),target)
        def show(session):
            reply = prompt(session)
            if reply.returncode:
                raise RuntimeError("writable_hook")
            context = (json.loads(reply.stdout or b"{}").get("hookSpecificOutput") or {}).get("additionalContext","")
            return "load_config" in context
        def count():
            events=json.loads(cli("events","--limit","1000","--json"))["outcome"]["events"]
            return sum(e["event"].get("type")=="inflight_delivered" and
                       e["event"].get("session_id")=="claude-code.lost" for e in events)
        daemon=subprocess.Popen([binary,"daemon","--state-dir",state],cwd=root,env=env,
                                stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        try:
            poll("readiness",lambda: cli("status","--json"))
            for name,directory in (("app",reader),("tree",peer)):
                cli("workspace","add",name,str(directory),"--request-id","ws-"+name)
                poll("index",lambda: json.loads(cli("graph","symbol",name,"parse_config","--json"))
                     ["outcome"]["coverage"]["current_files"] == 3)
            path = peer / "src/config.rs"
            renamed = original.replace("parse_config","load_config")
            base = dict(session_id="editor", tool_name="Read", tool_use_id="read",
                        tool_input=dict(file_path=str(path)))
            hook("tree",peer,dict(base,hook_event_name="PostToolUse")).check_returncode()
            base.update(tool_name="Write",tool_use_id="write",tool_input=dict(file_path=str(path),content=renamed))
            hook("tree",peer,dict(base,hook_event_name="PreToolUse")).check_returncode()
            path.write_text(renamed)
            hook("tree",peer,dict(base,hook_event_name="PostToolUse")).check_returncode()
            poll("indexed_rename",lambda: any(n.get("name") == "load_config" for n in
                 json.loads(cli("graph","inflight","app","--json"))["outcome"]["inflight"]))
            for name in ("lost","control"):
                identity="claude-code."+name
                cli("session","start",identity,"app","--request-id",name)
                cli("intent","set",identity,"src/config.rs","--request-id","intent-"+name)
            before=count()
            with open(os.devnull,"rb") as denied:
                code=prompt("lost",denied).returncode
            after=count()
            retried=show("lost")
            after_retry=count()
            duplicate=show("lost")
            control=show("control")
            return dict(failed_stream_exit=code, counts=[before,after,after_retry],
                        retry_received= retried, repeat_received=duplicate, control_received=control,
                        passed=(code != 0 and [before,after,after_retry] == [0,0,1] and retried
                                and not duplicate and control))
        finally:
            daemon.terminate()
            try:
                daemon.wait(timeout=3)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    try:
        result = run(parser.parse_args().binary.resolve(strict=True))
    except (RuntimeError, subprocess.SubprocessError, OSError) as error:
        result = dict(passed=None, reason=str(error) if isinstance(error, RuntimeError) else type(error).__name__)
    print(json.dumps(result, sort_keys=True))
    raise SystemExit(0 if result["passed"] else 1)
