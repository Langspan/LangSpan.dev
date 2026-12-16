"""Integrity of shared files after a stand-in trial. Expected content of each file the agents changed =
the fixture version with every successful Edit/Write the agents' transcripts show, applied in
PostToolUse order. Compared with the final file in the shared checkout; any torn or lost write fails.
Also prints PreToolUse wait p50/max (ms) for Edit/Write. Usage: integrity.py TRIAL_DIR"""
import json, sys, glob, os, subprocess, difflib, statistics
d = sys.argv[1]; plan = json.load(open(d + "/plan.json")); trunk = d + "/work/trunk"; base = plan.get("base")
post = {}
for f in glob.glob(d + "/hooks-s*.jsonl"):
    for l in open(f):
        e = json.loads(l)
        if e.get("event") == "PostToolUse" and e.get("tool_use_id"): post[e["tool_use_id"]] = e["at"]
if base is None or not os.path.isdir(trunk):
    print("integrity n/a (no shared checkout in this arm)"); ops = []
else:
    uses, ok = {}, set()
    for f in glob.glob(d + "/runner/*/agent-s*.stdout"):
        for l in open(f):
            try: e = json.loads(l)
            except ValueError: continue
            if e.get("type") not in ("assistant", "user"): continue
            for b in e["message"]["content"]:
                if b.get("type") == "tool_use" and b["name"] in ("Edit", "Write"): uses[b["id"]] = (b["name"], b["input"])
                if b.get("type") == "tool_result" and not b.get("is_error"): ok.add(b["tool_use_id"])
    ops = sorted((post.get(i, "~"), i, *uses[i]) for i in uses if i in ok)
    want = {}
    for at, i, name, inp in ops:
        p = os.path.relpath(inp["file_path"], trunk)
        if p not in want: want[p] = subprocess.run(["git", "-C", trunk, "show", f"{base}:{p}"], capture_output=True, text=True).stdout
        if name == "Write": want[p] = inp["content"]
        elif inp["old_string"] in want[p]: want[p] = want[p].replace(inp["old_string"], inp["new_string"], -1 if inp.get("replace_all") else 1)
        else: print(f"integrity NOTE {p}: edit {i[-6:]} old_string absent from expected content at its turn")
    bad = []
    for p, w in want.items():
        try: got = open(f"{trunk}/{p}").read()
        except OSError: got = ""
        if got != w:
            bad.append(p); print(f"integrity BROKEN {p}")
            for l in list(difflib.unified_diff(w.splitlines(), got.splitlines(), "expected", "actual", lineterm=""))[:12]: print("   ", l)
    if not bad: print(f"integrity ok ({len(want)} changed file(s), {len(ops)} successful write(s))")
waits = []
for f in glob.glob(d + "/hooks-s*.jsonl"):
    for l in open(f):
        e = json.loads(l)
        if e.get("event") == "PreToolUse" and e.get("tool") in ("Edit", "Write") and e.get("elapsed_ms") is not None: waits.append(e["elapsed_ms"])
if waits: print(f"pretooluse_ms p50={statistics.median(waits):.0f} max={max(waits):.0f} n={len(waits)}")
