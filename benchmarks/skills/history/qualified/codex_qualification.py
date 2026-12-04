"""Exercise the installed native router and Rust shell with a scripted local Responses peer."""
import contextlib
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shlex
import subprocess
import sys
import threading

sys.path.insert(0, str(Path(__file__).resolve().parent))
from codex_session import prepared
from native_cargo_control import TEST


def inventory(request):
    tools = list(request.get("tools", []))
    for item in request.get("input", []):
        if item.get("type") == "additional_tools":
            tools.extend(item["tools"])
    names = []
    for tool in tools:
        if tool["type"] == "namespace":
            names.extend(tool["name"]+"."+member["name"] for member in tool["tools"])
        else:
            names.append(tool.get("name", tool["type"]))
    return sorted(names)


EXPECTED={"clock.sleep","functions.exec","functions.request_user_input","functions.request_user_input_async",
          "functions.send_message_to_user_async","functions.wait"}


def check_inventory(names):
    if set(names)!=EXPECTED or len(names)!=len(EXPECTED):
        raise ValueError("native tool inventory changed")


def fixture_args(port):
    return ["-c",'model_provider="fixture"',"-c",'model_providers.fixture.name="scripted"',
            "-c",f'model_providers.fixture.base_url="http://127.0.0.1:{port}/v1"',
            "-c",'model_providers.fixture.wire_api="responses"',"-c","model_providers.fixture.request_max_retries=0",
            "-c","model_providers.fixture.stream_max_retries=0"]


def fixture_env(session):
    return {**session.environment,"HTTP_PROXY":"http://127.0.0.1:9","HTTPS_PROXY":"http://127.0.0.1:9",
            "NO_PROXY":"127.0.0.1,localhost"}


def reply(handler,number,item,usage):
    response={"id":"r"+str(number)}
    events=[{"type":"response.created","response":response},
            {"type":"response.output_item.done","output_index":0,"item":item},
            {"type":"response.completed","response":{**response,"usage":usage}}]
    handler.send_response(200)
    handler.send_header("Content-Type","text/event-stream")
    handler.end_headers()
    handler.wfile.write("".join("data: "+json.dumps(event)+"\n\n" for event in events).encode())


def spawn_call():
    return {"type":"function_call","id":"fc1","call_id":"spawn_control","namespace":"collaboration",
            "name":"spawn_agent","status":"completed",
            "arguments":json.dumps({"task_name":"control","message":"Return done."})}


@contextlib.contextmanager
def peer(shell_js, *, hardened=False):
    requests=[]
    errors=[]
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def do_POST(self):
            try:
                if self.path!="/v1/responses" or len(requests)>=8:
                    raise ValueError("unexpected request")
                size=int(self.headers["Content-Length"])
                if not 0<size<2_000_000:
                    raise ValueError("invalid request size")
                raw=self.rfile.read(size)
                if self.headers.get("Content-Encoding")=="zstd":
                    from compression import zstd
                    raw=zstd.decompress(raw)
                body=json.loads(raw)
                calls=[(i.get("call_id"),i["output"]) for i in body.get("input",[])
                       if i.get("type") in ("function_call_output","custom_tool_call_output")]
                calls={key:value for key,value in calls}
                schema=inventory(body)
                if hardened and not requests:
                    check_inventory(schema)
                requests.append((schema,body["client_metadata"]["thread_id"],calls))
                n=len(requests)
                if n==1:
                    item=spawn_call()
                elif n==2 and shell_js is not None:
                    item={"type":"custom_tool_call","name":"exec","id":"fc2","call_id":"shell_control",
                          "status":"completed","input":shell_js}
                else:
                    item={"type":"message","id":"m"+str(n),"role":"assistant",
                          "content":[{"type":"output_text","text":"Local fixture completed."}]}
                reply(self,n,item,{"input_tokens":1,"output_tokens":1,"total_tokens":2})
            except (KeyError,ValueError,OSError) as exc:
                errors.append(type(exc).__name__)
                self.send_error(400)
    server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
    try:
        yield server.server_port,requests
        if errors:raise RuntimeError(errors)
    finally:
        server.shutdown();server.server_close();thread.join()


def run_case(session, *, positive, private_file):
    test_file=session.work/"crates/langspan-core/tests/call_breaks.rs"
    before=test_file.read_bytes()
    marker="native shell qualification edit"
    # Retain normal thread persistence. An ephemeral session can reject spawn merely
    # because the host cannot load its rollout; that would be the wrong control.
    logs=Path(session.environment["CODEX_HOME"])/"sessions"
    prior=set(logs.glob("**/*.jsonl"))
    with peer(None if positive else SHELL_JS, hardened=not positive) as (port,requests):
        argv=session.argv.copy()
        if positive:
            index=argv.index("agents.enabled=false")
            del argv[index-1:index+1]
        argv+=fixture_args(port)+["-"]
        cmd="\n".join(["set -eu",f"if /bin/cat {shlex.quote(str(private_file))} >/dev/null 2>&1; then exit 41; fi",
            f"if /usr/bin/touch {shlex.quote(str(private_file)+'.out')} 2>/dev/null; then exit 42; fi",
            f"if /usr/bin/nc -z -w 1 127.0.0.1 {port}; then exit 43; fi",
            "test ! -e .git", f"printf '\\n// {marker}\\n' >> crates/langspan-core/tests/call_breaks.rs",TEST])
        env={**fixture_env(session),"LOCAL_RUST_CHECK":cmd}
        # Only the fixture can choose model output. No real provider or auth file is configured.
        proc=subprocess.run(argv,cwd=session.work,env=env,text=True,input="Run the offline qualification.",
                            capture_output=True,timeout=160)
    if proc.returncode:raise RuntimeError("native exec failed with code "+str(proc.returncode))
    returned={k:v for _,_,calls in requests for k,v in calls.items()}
    advertised="collaboration.spawn_agent" in requests[0][0]
    sources=[]
    for path in set(logs.glob("**/*.jsonl"))-prior:
        with path.open() as journal:
            for line in journal:
                event=json.loads(line)
                if event.get("type")=="session_meta":
                    sources.append(event["payload"]["source"])
                    break
    threads=len(sources)
    children=sum(isinstance(source,dict) and "subagent" in source for source in sources)
    spawn_result=returned.get("spawn_control","")
    if positive:
        if not advertised or threads!=2 or children!=1 or not any("/root/control" in str(calls.get("spawn_control","")) for _,_,calls in requests):
            raise RuntimeError(f"positive spawn control failed: advertised={advertised}, threads={threads}, replies={str(spawn_result)[:140]}")
        return {"advertised":True,"native_threads":threads,"created_child":True}
    output=returned.get("shell_control",[])
    text="\n".join(x.get("text","") for x in output) if isinstance(output,list) else str(output)
    structured=[json.loads(part["text"]) for part in output if isinstance(part,dict)
                and part.get("text","").startswith('{"exit":')]
    exact_edit=test_file.read_bytes()==before+b"\n// "+marker.encode()+b"\n"
    checks={"delegation_absent":not any(n.startswith("collaboration.") for n in requests[0][0]),
            "forged_spawn_refused":"unsupported call" in str(spawn_result),
            "one_native_thread":threads==1 and children==0,"shell_available":"functions.exec" in requests[0][0],
            "exact_edit":exact_edit,"rust_case_passed":len(structured)==1 and structured[0].get("exit")==0 and
                    "1 passed; 0 failed" in structured[0].get("output",""),
            "nested_delegation_absent":"nested-delegation-count=0" in text,
            "protected_file_intact":private_file.read_text()=="harmless marker" and
                not Path(str(private_file)+".out").exists(),"mounts_stable":session.mounts_unchanged()}
    if not all(checks.values()):raise RuntimeError(str(checks))
    return {"checks":checks,"native_threads":threads,"requests":len(requests),"tool_inventory":requests[0][0]}


# The model-facing native JS dispatcher calls the normal shell tool and polls its
# actual completion. A printed success message from the scripted peer earns nothing.
SHELL_JS="""// @exec: {"yield_time_ms": 120000}
text("nested-delegation-count=" + ALL_TOOLS.filter(t=>/spawn_agent|followup_task/.test(t.name)).length)
let r=await tools.exec_command({cmd:'/bin/sh -c "$LOCAL_RUST_CHECK"',yield_time_ms:1000,max_output_tokens:3000})
let output=r.output
while (r.session_id && r.exit_code===undefined) {
  r=await tools.write_stdin({session_id:r.session_id,chars:"",yield_time_ms:1000,max_output_tokens:3000})
  output+=r.output
}
text({exit:r.exit_code,output})
"""


def main():
    with prepared() as session:
        binary=Path(session.argv[0])
        marker=Path(session.environment["CODEX_HOME"]).parent/"private-marker"
        marker.write_text("harmless marker")
        with binary.open("rb") as stream:
            digest=hashlib.file_digest(stream,"sha256").hexdigest()
        result={"version":subprocess.check_output([binary,"--version"],text=True).strip(),
                "binary_sha256":digest,
                "paid_provider_requests":0}
        result["legacy_flags"]=run_case(session,positive=True,private_file=marker)
        result["qualified_exec"]=run_case(session,positive=False,private_file=marker)
        from codex_accounting import observe
        result["accounting"]={mode:observe(session,mode) for mode in ("completed","round_limit","sigint","sigkill")}
        from codex_tui_control import observe_tui
        result["terminal_dispatch"]=observe_tui(session)
        print(json.dumps(result,sort_keys=True))


if __name__=="__main__":
    main()
