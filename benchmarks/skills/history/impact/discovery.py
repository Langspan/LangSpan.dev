"""Retrospective, privacy-preserving coding of Bash activity before the first apparent source edit."""
import argparse
import json
from pathlib import Path
import re

# This retrospective coding list comes from the failed patches, not graph input.
CONSUMERS = ("tests/hook.rs","tests/mcp.rs","tests/codex.rs","src/store.rs","src/main.rs")
EDIT = re.compile(r"""\.write_(?:bytes|text)\(|open\([^\n]*?['"](?:w|a)b?['"]|(?:sed|perl)\s+-[^\n ;]*i|cat\s*>[^&]|\bpatch\s+-p|git\s+apply|tee\s+[^|]*?\.rs\b""")
READ = re.compile(r"\b(?:cat|sed|head|tail|rg|grep|awk)\b")


def classify(events):
    requests = {}
    paths = {p:{"named_in_command":False,"mentioned_in_returned_output":False} for p in CONSUMERS}
    calls = 0
    edit = None
    for e in events:
        kind = e.get("type")
        for b in e.get("message",{}).get("content",[]):
            if kind == "assistant" and b.get("type") == "tool_use" and b.get("name") == "Bash":
                calls += 1
                cmd = b.get("input",{}).get("command","")
                if EDIT.search(cmd):
                    edit = calls
                    break
                requests[b.get("id")] = cmd
                for name in paths:
                    if name in cmd and READ.search(cmd):
                        paths[name]["named_in_command"] = True
            if kind == "user" and b.get("type") == "tool_result" and b.get("tool_use_id") in requests:
                out = b.get("content","")
                if isinstance(out,list):
                    out = " ".join(c.get("text","") for c in out if isinstance(c,dict))
                for name in paths:
                    if name in out:
                        paths[name]["mentioned_in_returned_output"] = True
        if edit is not None:
            break
    return {"first_apparent_edit_call":edit,"observed_paths":paths}


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("private_run",type=Path)
    args=p.parse_args()
    for row in map(json.loads,(args.private_run/"results.jsonl").read_text().splitlines()):
        data=json.loads((args.private_run/row["run_id"]/"events-0.json").read_text())
        print(json.dumps({"run_id":row["run_id"],**classify(data)},sort_keys=True))
