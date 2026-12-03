"""Observe one real Codex file-change notification using an offline model fixture."""

import json
import os
import queue
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ORIGINAL = "old worker line\n" + "untouched\n" * 12 + "old peer line\n"
BEFORE = ORIGINAL.replace("old peer line", "pre-existing edit")
AFTER = BEFORE.replace("old worker line", "hello from worker")
PATCH = "*** Begin Patch\n*** Update File: worker.txt\n@@\n-old worker line\n+hello from worker\n*** End Patch"


class Model(BaseHTTPRequestHandler):
    """On the first request issue one patch, then end the turn."""

    def log_message(self, *_):
        pass

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        if self.headers.get("Content-Encoding") == "zstd":
            data = subprocess.run(
                ["zstd", "-dqc"], input=data, capture_output=True, check=True
            ).stdout
        tools = {(tool["type"], tool.get("name")) for tool in json.loads(data)["tools"]}
        self.server.requests += 1
        if self.server.requests == 1:
            item = {"id": "fc_fixture", "call_id": "patch_fixture", "status": "completed"}
            if ("custom", "apply_patch") in tools:
                item.update(type="custom_tool_call", name="apply_patch", input=PATCH)
            else:
                assert ("function", "exec_command") in tools
                item.update(
                    type="function_call", name="exec_command",
                    arguments=json.dumps({"cmd": f"apply_patch <<'PATCH'\n{PATCH}\nPATCH"}),
                )
        else:
            item = {"id": "msg_fixture", "type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "Done."}]}
        response = {"id": f"response_{self.server.requests}"}
        events = [
            {"type": "response.created", "response": response},
            {"type": "response.output_item.added", "output_index": 0, "item": item},
            {"type": "response.output_item.done", "output_index": 0, "item": item},
            {"type": "response.completed", "response": {**response, "status": "completed",
             "output": [item], "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}}},
        ]
        body = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def verify(process, root):
    messages = queue.Queue()

    def read_messages():
        for line in process.stdout:
            messages.put(json.loads(line))

    threading.Thread(target=read_messages, daemon=True).start()

    def send(method, params, request_id=None):
        message = {"method": method, "params": params}
        if request_id is not None:
            message["id"] = request_id
        process.stdin.write(json.dumps(message) + "\n")
        process.stdin.flush()

    def result(request_id):
        while True:
            message = messages.get(timeout=20)
            if message.get("id") == request_id:
                return message["result"]

    send("initialize", {"clientInfo": {"name": "langspan_probe", "version": "1"}}, 1)
    result(1)
    send("initialized", {})
    send("thread/start", {"cwd": str(root), "ephemeral": True, "approvalPolicy": "never",
                          "sandbox": "workspace-write"}, 2)
    launched = result(2)
    assert launched["sandbox"]["type"] == "workspaceWrite" and launched["cwd"] == str(root)
    thread_id = launched["thread"]["id"]
    send("turn/start", {"threadId": thread_id, "input": [
        {"type": "text", "text": "Use apply_patch to change old worker line to hello from worker in worker.txt."}
    ]}, 3)
    turn_id = result(3)["turn"]["id"]
    changes = []
    while True:
        message = messages.get(timeout=20)
        params = message.get("params", {})
        item = params.get("item", {})
        if message.get("method") == "item/completed" and item.get("type") == "fileChange":
            assert (params["threadId"], params["turnId"]) == (thread_id, turn_id)
            assert item["status"] == "completed"
            changes.extend(item["changes"])
        if message.get("method") == "turn/completed":
            assert params["turn"]["status"] == "completed"
            break
    assert len(changes) == 1
    change, = changes
    assert (root / change["path"]).resolve() == root / "worker.txt"
    assert change["kind"]["type"] == "update"
    edits = [line for line in change["diff"].splitlines() if line.startswith(("+", "-"))]
    assert edits == ["-old worker line", "+hello from worker"]
    assert (root / "worker.txt").read_text() == AFTER
    print("PASS: native attribution matched the worker hunk and excluded the pre-existing edit.")


def run(base, server):
    repo, root, profile = base / "repo", base / "linked", base / "profile"
    profile.mkdir(mode=0o700)
    subprocess.run(["git", "init", "-qb", "base", repo], check=True)
    (repo / "worker.txt").write_text(ORIGINAL)
    subprocess.run(["git", "-C", repo, "add", "worker.txt"], check=True)
    subprocess.run(["git", "-C", repo, "-c", "user.name=Fixture", "-c",
                    "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false",
                    "commit", "--allow-empty", "-qm", "fixture"], check=True)
    subprocess.run(["git", "-C", repo, "worktree", "add", "-qb", "worker", root], check=True)
    (root / "worker.txt").write_text(BEFORE)
    cmd = ["codex", "app-server", "--listen", "stdio://"]
    settings = [
        'model_provider="local_fixture"', 'model="gpt-5.4"',
        'model_providers.local_fixture.name="Fixture"',
        f'model_providers.local_fixture.base_url="http://127.0.0.1:{server.server_port}/v1"',
        'model_providers.local_fixture.wire_api="responses"',
        'model_providers.local_fixture.supports_websockets=false',
        'model_providers.local_fixture.requires_openai_auth=false',
    ]
    for setting in settings:
        cmd.extend(["-c", setting])
    env = {key: os.environ[key] for key in ["PATH", "HOME", "TMPDIR"] if key in os.environ}
    env.update(CODEX_HOME=str(profile), GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          text=True, cwd=root, env=env) as process:
        try:
            verify(process, root)
        finally:
            process.terminate()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=Path.home()) as tmp, ThreadingHTTPServer(
            ("127.0.0.1", 0), Model) as server:
        server.requests = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            run(Path(tmp).resolve(), server)
        finally:
            server.shutdown()
