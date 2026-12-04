"""One separate genuine Codex TUI mechanics run. Reuse its graded task and tool confinement."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import signal
import struct
import subprocess
import termios
import time

import native_enroll
import native_host
import native_run
import native_sandbox as sandbox


def journal(config):
    calls=set()
    tokens=None
    complete=False
    for path in config.glob("sessions/**/*.jsonl"):
        with path.open() as f:
            for line in f:
                try: e=json.loads(line)
                except ValueError: continue
                data=e.get("payload",{})
                if e.get("type")=="response_item" and data.get("type") in ("function_call","custom_tool_call"):
                    calls.add(data.get("call_id"))
                if e.get("type")=="event_msg" and data.get("type")=="task_complete":
                    complete=True
                if data.get("type")=="token_count":
                    known=(data.get("info") or {}).get("total_token_usage") or {}
                    tokens=known.get("total_tokens",tokens)
    return len(calls),tokens,complete


def run(root):
    key="terminal-codex-interactive-1"
    private=root/key
    work,tmp,config=native_enroll.prepare(private,"codex")
    subprocess.run(["cp","-cR",root/"original",work],check=True)
    cmd=[str(native_host.hosts.executable("codex")),"--no-daemon","--no-alt-screen","-a","never",
         "-m","gpt-6.2-sol",*sandbox.options(work,tmp),"-c",'web_search="disabled"',
         "-c",'model_reasoning_effort="low"',"-c",'shell_environment_policy.inherit="all"',
         "-c","projects={"+json.dumps(str(work))+'={trust_level="trusted"}}']
    for f in ("hooks","apps","plugins","multi_agent","skill_search","memories"):
        cmd+=["--disable",f]
    cmd+=["Work on this offline Rust checkout using native coding tools. Implement and verify the task. "
          +native_run.TASKS["terminal"][3]]
    env=sandbox.shell_env(work,tmp)
    env["CODEX_HOME"]=str(config)
    start=time.monotonic(); pid,master=pty.fork()
    if pid==0:
        os.chdir(work);os.execve(cmd[0],cmd,env)
    fcntl.ioctl(master,termios.TIOCSWINSZ,struct.pack("HHHH",40,130,0,0))
    transcript=bytearray(); deadline=start+240
    total=None; tools=0; done=False; failure="time_limit"
    try:
        while time.monotonic()<deadline:
            if select.select([master],[],[],.5)[0]:
                try: chunk=os.read(master,65536)
                except OSError: break
                transcript.extend(chunk)
                if b"\x1b[6n" in chunk: os.write(master,b"\x1b[1;1R")
            tools,total,done=journal(config)
            if done: failure=None; break
            if tools>=30: failure="tool_limit";break
            if len(transcript)>4_000_000: failure="output_limit";break
    finally:
        try: os.killpg(pid,signal.SIGTERM)
        except ProcessLookupError: pass
        os.close(master)
        os.waitpid(pid,0)
    (private/"private-terminal-bytes").write_bytes(transcript)
    paths,diff=native_run.patch(root/"original",work)
    (private/"candidate.patch").write_text(diff)
    row=dict(run_id=key,arm="interactive_mechanics",task="terminal",host="codex",repeat=1,order=None,
             original=native_run.TASKS["terminal"][0],phases=[{"tools":tools,"tokens":total,"usd":None,
             "failure":failure,"elapsed_s":round(time.monotonic()-start,2)}],candidate_changed=bool(paths),
             changed_paths=paths,checkpoint_triggered=False,checkpoint_final=None,checkpoint_repair=False,
             checkpoint_refused=False,intervened=0,violations=None,real_pty=True,screen_bytes=len(transcript),
             patch_sha256=hashlib.sha256(diff.encode()).hexdigest())
    (private/"attempt.json").write_text(json.dumps(row))
    print(key,row["phases"],paths,flush=True)

if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);a=p.parse_args()
    os.umask(0o077);run(a.root)
