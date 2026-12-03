"""Verify hunk attribution for two overlapping native Codex turns in one linked checkout."""

import json
import os
import queue
import subprocess
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ORIGINAL = "old worker line\n" + "untouched\n" * 12 + "untouched peer target\n" + "padding\n" * 12 + "old peer line\n"
BEFORE = ORIGINAL.replace("old peer line", "pre-existing edit")
AFTER = BEFORE.replace("old worker line", "hello from worker")


def patch(old, new):
    return f"*** Begin Patch\n*** Update File: worker.txt\n@@\n-{old}\n+{new}\n*** End Patch"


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
        item = self.next_item(tools)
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

    def next_item(self, tools):
        if self.server.requests == 1:
            item = {"id": "fc_fixture", "call_id": "patch_fixture", "status": "completed"}
            if ("custom", "apply_patch") in tools:
                item.update(type="custom_tool_call", name="apply_patch", input=self.server.patch)
            else:
                assert ("function", "exec_command") in tools
                item.update(
                    type="function_call", name="exec_command",
                    arguments=json.dumps({"cmd": f"apply_patch <<'PATCH'\n{self.server.patch}\nPATCH"}),
                )
        else:
            self.server.applied.set()
            if not self.server.finish.wait(20):
                self.send_error(503, "fixture turn timed out")
                raise TimeoutError("fixture turn timed out")
            item = {"id": "msg_fixture", "type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "Done."}]}
        return item


def verify(process, root, old, new):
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
        {"type": "text", "text": f"Use apply_patch to change {old} to {new} in worker.txt."}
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
    assert edits == [f"-{old}", f"+{new}"]
    return thread_id


def linked_checkout(base):
    repo, root = base / "repo", base / "linked"
    subprocess.run(["git", "init", "-qb", "base", repo], check=True)
    (repo / "worker.txt").write_text(ORIGINAL)
    subprocess.run(["git", "-C", repo, "add", "worker.txt"], check=True)
    subprocess.run(["git", "-C", repo, "-c", "user.name=Fixture", "-c",
                    "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false",
                    "commit", "--allow-empty", "-qm", "fixture"], check=True)
    subprocess.run(["git", "-C", repo, "worktree", "add", "-qb", "worker", root], check=True)
    (root / "worker.txt").write_text(BEFORE)
    return root


def run(root, profile, server, old, new):
    profile.mkdir(mode=0o700)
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
            return verify(process, root, old, new)
        finally:
            process.terminate()


def fixture_server(server, old, new):
    server.requests = 0
    server.patch = patch(old, new)
    server.applied = threading.Event()
    server.finish = threading.Event()
    threading.Thread(target=server.serve_forever, daemon=True).start()


if __name__ == "__main__":
    old_a, new_a = "old worker line", "hello from worker"
    old_b, new_b = "untouched peer target", "hello from peer"
    with tempfile.TemporaryDirectory(dir=Path.home()) as tmp, ThreadingHTTPServer(
        ("127.0.0.1", 0), Model
    ) as first, ThreadingHTTPServer(("127.0.0.1", 0), Model) as second:
        base = Path(tmp).resolve()
        root = linked_checkout(base)
        fixture_server(first, old_a, new_a)
        fixture_server(second, old_b, new_b)
        second.finish.set()
        try:
            with ThreadPoolExecutor(max_workers=1) as workers:
                worker = workers.submit(run, root, base / "profile-a", first, old_a, new_a)
                try:
                    assert first.applied.wait(30), "first worker did not apply its patch"
                    assert (root / "worker.txt").read_text() == AFTER
                    peer_id = run(root, base / "profile-b", second, old_b, new_b)
                finally:
                    first.finish.set()
                assert worker.result(timeout=30) != peer_id
            assert (root / "worker.txt").read_text() == AFTER.replace(old_b, new_b)
            print("PASS: overlapping native Codex turns each reported only their own hunk; the owner edit survived.")
        finally:
            first.shutdown()
            second.shutdown()
