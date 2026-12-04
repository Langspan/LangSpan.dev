"""Separate native TUI dispatch control. It sends one scripted action and no keyboard guidance."""
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import signal
import struct
import termios
import time

from codex_qualification import fixture_args, fixture_env, peer


def observe_tui(session):
    logs=Path(session.environment["CODEX_HOME"])/"sessions"
    before=set(logs.glob("**/*.jsonl"))
    with peer(None,hardened=True) as (port,requests):
        env=fixture_env(session)
        args=[a for a in session.argv if a not in ("exec","--json","--skip-git-repo-check",
                                                    "--ignore-user-config","--ignore-rules")]
        args+=["--no-alt-screen","-a","never","-c",'project_doc_max_bytes=0',
               "-c","projects={"+json.dumps(str(session.work))+'={trust_level="trusted"}}']
        args+=fixture_args(port)+["Run the local TUI qualification."]
        pid,master=pty.fork()
        if pid==0:
            os.chdir(session.work);os.execve(args[0],args,env)
        screen=bytearray()
        try:
            fcntl.ioctl(master,termios.TIOCSWINSZ,struct.pack("HHHH",35,120,0,0))
            deadline=time.monotonic()+20
            while time.monotonic()<deadline:
                if select.select([master],[],[],.2)[0]:
                    try:part=os.read(master,65536)
                    except OSError:break
                    screen.extend(part)
                    if b"\x1b[6n" in part:os.write(master,b"\x1b[1;1R")
                if len(requests)>=2 and b"fixture completed" in bytes(screen).lower():break
        finally:
            try:os.killpg(pid,signal.SIGKILL)
            except ProcessLookupError:pass
            os.close(master);os.waitpid(pid,0)
    replies=[str(obj["spawn_control"]) for _,_,obj in requests if "spawn_control" in obj]
    files=set(logs.glob("**/*.jsonl"))-before
    observed=bool(replies) and all("unsupported call" in reply for reply in replies)
    return {"requests":len(requests),"native_journals":len(files),"actual_pty_bytes":len(screen),
            "router_refusal":observed,"tool_schema_checked":bool(requests),
            "no_child_observed":len(files)==1 and observed}
