"""Observe native terminal usage after an admission stop or interruption. No credential is used."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import subprocess
import threading

from codex_qualification import check_inventory, fixture_args, fixture_env, inventory, reply, spawn_call


def observe(session, mode):
    began_second=threading.Event()
    finished=threading.Event()
    replies=[]
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def do_POST(self):
            raw=self.rfile.read(int(self.headers["Content-Length"]))
            if self.headers.get("Content-Encoding")=="zstd":
                from compression import zstd
                raw=zstd.decompress(raw)
            query=json.loads(raw)
            if self.path!="/v1/responses": self.send_error(404);return
            check_inventory(inventory(query))
            if replies:
                began_second.set()
                if mode=="round_limit":
                    # No second synthetic completion or usage record is generated.
                    self.send_error(400,"one scripted round already admitted")
                    return
                if mode in ("sigint","sigkill"):
                    finished.wait(12)
                    return
            number=len(replies)+1
            item=spawn_call() if number==1 else {"id":"m2","type":"message","role":"assistant",
                    "content":[{"type":"output_text","text":"Control finished."}]}
            usage={"input_tokens":11*number,"output_tokens":3*number,"total_tokens":14*number}
            replies.append(usage)
            reply(self,number,item,usage)
    server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
    logs=Path(session.environment["CODEX_HOME"])/"sessions"
    previous=set(logs.glob("**/*.jsonl"))
    argv=session.argv+fixture_args(server.server_port)+["-"]
    env=fixture_env(session)
    proc=subprocess.Popen(argv,cwd=session.work,env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL,text=True,start_new_session=True)
    try:
        proc.stdin.write("Local native accounting control.");proc.stdin.close();proc.stdin=None
        if not began_second.wait(12):raise RuntimeError("did not receive second native request")
        if mode in ("sigkill","sigint"):
            os.killpg(proc.pid,signal.SIGKILL if mode=="sigkill" else signal.SIGINT)
        forced=False
        try:stdout,_=proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            if mode!="sigint":raise
            forced=True;os.killpg(proc.pid,signal.SIGKILL);stdout,_=proc.communicate(timeout=5)
    finally:
        finished.set()
        if proc.poll() is None:os.killpg(proc.pid,signal.SIGKILL);proc.wait(timeout=5)
        server.shutdown();server.server_close();thread.join()
    terminal=None
    for line in stdout.splitlines():
        event=json.loads(line)
        if event.get("type")=="turn.completed":
            usage=event["usage"];terminal=usage["input_tokens"]+usage["output_tokens"]
    known=[]
    for path in set(logs.glob("**/*.jsonl"))-previous:
        for line in path.read_text().splitlines():
            event=json.loads(line);data=event.get("payload",{})
            if data.get("type")=="token_count":
                n=((data.get("info") or {}).get("total_token_usage") or {}).get("total_tokens")
                if type(n) is int:known.append(n)
    total=sum(r["total_tokens"] for r in replies)
    if mode=="completed" and (total!=42 or terminal!=42):raise RuntimeError("completed meter did not reconcile")
    if mode!="completed" and total!=14:raise RuntimeError("invalid stop control")
    return {"scripted_completed_rounds":len(replies),"scripted_tokens":total,"native_terminal_tokens":terminal,
            "last_persisted_tokens":known[-1] if known else None,"native_returncode":proc.returncode,
            "interrupt_needed_forced_kill":forced}
