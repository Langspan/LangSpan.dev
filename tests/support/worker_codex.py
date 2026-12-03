"""Deterministic app-server protocol stand-in for the broker's CLI tests."""
import json
import os
import subprocess
import sys
import uuid
from pathlib import Path

thread, turn = str(uuid.uuid4()), str(uuid.uuid4())
root = Path.cwd()


def send(message):
    print(json.dumps(message), flush=True)


for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    if method == "initialized":
        continue
    if method == "initialize":
        result = {}
    elif method == "thread/start":
        result = {"thread": {"id": thread}, "cwd": str(root), "approvalPolicy": "never",
                  "sandbox": {"type": "workspaceWrite", "writableRoots": []}}
    elif method == "turn/start":
        result = {"turn": {"id": turn}}
    else:
        sys.exit(1)
    send({"id": request["id"], "result": result})
    if method != "turn/start":
        continue
    # The native release fixture uses real Codex; here the stand-in emits a
    # completed typed edit and the existing tool script exercises the CLI.
    if os.environ["WC_STUB_EDIT"] == "1":
        file = root / "shared.txt"
        text = file.read_text()
        assert "line 18\n" in text
        file.write_text(text.replace("line 18\n", "line 18 WORKER_OWNED_LINE\n"))
        item = {"id": "fixture-patch", "type": "fileChange", "status": "completed",
                "changes": [{"path": str(file), "kind": {"type": "update"},
                             "diff": "@@ -18 +18 @@\n-line 18\n+line 18 WORKER_OWNED_LINE\n"}]}
        send({"method": "item/completed", "params": {"threadId": thread, "turnId": turn, "item": item}})
    outcome = subprocess.run([sys.argv[1], "exec", *sys.argv[2:]],
                             input=request["params"]["input"][0]["text"], text=True)
    for item in [
        {"type": "commandExecution", "aggregatedOutput": "fixture test passed", "exitCode": 0},
        {"type": "agentMessage", "text": "Review the verified local commit."},
    ]:
        send({"method": "item/completed", "params": {"threadId": thread, "turnId": turn, "item": item}})
    send({"method": "turn/completed", "params": {"threadId": thread, "turn": {
        "id": turn, "status": "completed" if outcome.returncode == 0 else "failed"}}})
