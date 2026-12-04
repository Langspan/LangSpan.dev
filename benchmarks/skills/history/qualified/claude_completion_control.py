"""Test Bash background policy using the installed CLI and a private scripted endpoint."""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def stream_reply(number, args):
    tool = number == 1
    reason = "tool_use" if tool else "end_turn"
    usage = {"input_tokens": 20, "output_tokens": 15}
    if tool:
        block = {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {}}
        delta = {"type": "input_json_delta", "partial_json": json.dumps(args)}
    else:
        block = {"type": "text", "text": ""}
        delta = {"type": "text_delta", "text": "Done."}
    message = {"id": f"msg_{number}", "type": "message", "role": "assistant",
               "model": "claude-sonnet-4-6", "content": [], "stop_reason": None,
               "stop_sequence": None, "usage": usage}
    events = [
        ("message_start", {"message": message}),
        ("content_block_start", {"index": 0, "content_block": block}),
        ("content_block_delta", {"index": 0, "delta": delta}),
        ("content_block_stop", {"index": 0}),
        ("message_delta", {"delta": {"stop_reason": reason, "stop_sequence": None}, "usage": usage}),
        ("message_stop", {}),
    ]
    return "".join(f"event: {kind}\ndata: {json.dumps(dict(type=kind, **body))}\n\n"
                   for kind, body in events).encode()


class Endpoint(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path.startswith("/v1/messages/count_tokens"):
            data, content_type = b'{"input_tokens":20}', "application/json"
        elif self.path.startswith("/v1/messages") and body.get("stream"):
            self.server.requests.append(body)
            data = stream_reply(len(self.server.requests), self.server.args)
            content_type = "text/event-stream"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.end_headers()
        self.wfile.write(data)


def trial(binary, disable, request_background):
    with tempfile.TemporaryDirectory() as temp, ThreadingHTTPServer(("127.0.0.1", 0), Endpoint) as server:
        server.requests = []
        server.args = {"command": "sleep 1; printf completed > witness", "description": "Write marker"}
        if request_background:
            server.args["run_in_background"] = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env = dict(PATH="/usr/bin:/bin", HOME=temp, TMPDIR=temp, CLAUDE_CONFIG_DIR=temp,
                   ANTHROPIC_API_KEY="local-fixture-only", NO_PROXY="127.0.0.1,localhost",
                   HTTP_PROXY="http://127.0.0.1:9", HTTPS_PROXY="http://127.0.0.1:9",
                   ANTHROPIC_BASE_URL=f"http://127.0.0.1:{server.server_port}",
                   CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1")
        if disable:
            env["CLAUDE_CODE_DISABLE_BACKGROUND_TASKS"] = "1"
        argv = [binary, "-p", "--safe-mode", "--tools", "Bash", "--allowedTools", "Bash",
                "--permission-mode", "dontAsk", "--strict-mcp-config", "--setting-sources", "",
                "--disable-slash-commands", "--no-session-persistence", "--model", "sonnet",
                "--output-format", "stream-json", "--verbose", "--max-turns", "3", "Offline qualification"]
        proc = subprocess.Popen(argv, cwd=temp, env=env, start_new_session=True,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        try:
            stdout, _ = proc.communicate(timeout=25)
        finally:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait(timeout=5)
            server.shutdown()
        events = list(map(json.loads, stdout.splitlines()))
        bash = next(t for t in server.requests[0]["tools"] if t["name"] == "Bash")
        result_types = [e.get("subtype") if e["type"] == "system" else e["type"] for e in events]
        tool_results = [b for r in server.requests[1:] for m in r["messages"]
                        if isinstance(m["content"], list) for b in m["content"] if b["type"] == "tool_result"]
        error = any(b.get("is_error") and "run_in_background" in str(b["content"]) for b in tool_results)
        marker = Path(temp, "witness")
        return dict(disable_background=disable, request_background=request_background,
                    advertised="run_in_background" in bash["input_schema"]["properties"],
                    rejected_background_parameter=error, wrote_marker=marker.exists() and marker.read_text()=="completed",
                    background_starts=sum(e.get("subtype")=="task_started" and e.get("is_backgrounded") is True
                                          for e in events),
                    result_before_notification="task_notification" in result_types and
                    result_types.index("result") < result_types.index("task_notification"),
                    native_results=result_types.count("result"), exit_code=proc.returncode)


if __name__ == "__main__":
    binary = shutil.which("claude")
    assert binary
    baseline, denied, ordinary = (trial(binary, *settings) for settings in
                                  [(False, True), (True, True), (True, False)])
    assert baseline["advertised"] and baseline["wrote_marker"] and baseline["background_starts"] == 1
    assert denied["rejected_background_parameter"] and not denied["wrote_marker"]
    assert ordinary["wrote_marker"] and not ordinary["rejected_background_parameter"]
    for row in (denied, ordinary):
        assert not row["advertised"] and row["background_starts"] == 0 and row["native_results"] == 1
    assert all(row["exit_code"] == 0 for row in (baseline, denied, ordinary))
    print(json.dumps({"version": subprocess.check_output([binary, "--version"], text=True).strip(),
                      "paid_calls": 0, "controls": [baseline, denied, ordinary]}, indent=2))
