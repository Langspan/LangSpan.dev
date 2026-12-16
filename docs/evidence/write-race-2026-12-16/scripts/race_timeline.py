"""Timeline of one stand-in trial for SHARED-MINE-RACE: per session, the Edit windows on FILE
(PreToolUse/PostToolUse hook times), the lines its trail says it changed, and every
commit --mine call and its outcome. Usage: race_timeline.py TRIAL_DIR [FILE]"""
import json, sys, glob, os, re, subprocess
from datetime import datetime
d = sys.argv[1]; target = sys.argv[2] if len(sys.argv) > 2 else "shelf/labels.py"
t = lambda s: datetime.fromisoformat(s).timestamp() * 1000
sid2s = {}
for f in glob.glob(d + "/hooks-s*.jsonl"):
    n = re.search(r"hooks-s(\d+)", f).group(1)
    for l in open(f):
        e = json.loads(l)
        if e.get("session_id"): sid2s["claude-code." + e["session_id"]] = "s" + n; break
rows = []
for f in glob.glob(d + "/hooks-s*.jsonl"):
    s = "s" + re.search(r"hooks-s(\d+)", f).group(1)
    for l in open(f):
        e = json.loads(l)
        if e.get("tool") in ("Edit", "Write") and (e.get("file_path") or "").endswith(target):
            cov = ""
            for x in (e.get("stderr") or "").splitlines():
                try: cov = json.loads(x).get("coverage", "")
                except ValueError: pass
            rows.append((t(e["at"]), s, e["event"], e.get("tool_use_id"), cov))
trail = {}
for l in open(d + "/events.jsonl"):
    e = json.loads(l)["event"]
    if e["type"] == "trail_recorded":
        for ed in e["trail"].get("edited", []):
            if ed["path"] == target: trail[sid2s.get(e["trail"]["session_id"], "?")] = [(r["start_line"], r["end_line"]) for r in ed["lines"]]
cmds = []
for f in glob.glob(d + "/runner/*/agent-s*.stdout"):
    s = "s" + re.search(r"agent-s(\d+)", f).group(1); pending = {}
    clock = None
    for l in open(f):
        try: e = json.loads(l)
        except ValueError: continue
        if e.get("type") == "langspan_bench_clock": clock = e.get("monotonic_ns")
        if e.get("type") == "assistant":
            for b in e["message"]["content"]:
                if b.get("type") == "tool_use" and b["name"] == "Bash" and "commit --mine" in b["input"].get("command", ""): pending[b["id"]] = True
        if e.get("type") == "user":
            for b in e["message"]["content"]:
                if b.get("type") == "tool_result" and b["tool_use_id"] in pending:
                    c = b["content"] if isinstance(b["content"], str) else json.dumps(b["content"])
                    kind = ("HEAD-moved-twice" if "HEAD moved twice" in c else "AMBIGUOUS" if "could not tell whose" in c
                            else "committed" if c.startswith("Committed") else "other")
                    cmds.append((s, kind, c.replace("\n", " | ")[:160]))
print(f"## {d}")
print("result:", json.load(open(d + "/record.json"))["integrated_tests"], json.load(open(d + "/record.json"))["tasks_accepted"])
t0 = min(r[0] for r in rows) if rows else 0
print(f"\nEdit windows on {target} (ms from first hook):")
win = {}
for at, s, ev, tid, cov in sorted(rows):
    print(f"  {at - t0:8.0f}  {s}  {ev:11} {cov}")
    if ev == "PreToolUse" and cov == "admitted": win.setdefault(s, [at, None])
    if ev == "PostToolUse" and s in win and win[s][1] is None: win[s][1] = at
print("\nOverlaps (admitted Pre to Post):")
ss = sorted(win)
for i, a in enumerate(ss):
    for b in ss[i + 1:]:
        lo = max(win[a][0], win[b][0]); hi = min(win[a][1] or 0, win[b][1] or 0)
        print(f"  {a}[{win[a][0]-t0:.0f},{(win[a][1] or 0)-t0:.0f}] {b}[{win[b][0]-t0:.0f},{(win[b][1] or 0)-t0:.0f}] overlap_ms={max(0, hi - lo):.0f}")
print("\nTrail line ranges:", trail)
fx = subprocess.run(["git", "-C", d + "/work/trunk", "show", "HEAD~0:" + target], capture_output=True, text=True).stdout.splitlines()
wt = open(d + "/work/trunk/" + target).read().splitlines()
lines = sorted({n for rs in trail.values() for r in rs for n in range(r[0], r[1] + 1)})
print("Working-tree text at those lines (duplicate text flagged):")
for n in lines:
    if n <= len(wt):
        dup = [i + 1 for i, x in enumerate(wt) if x == wt[n - 1] and i + 1 != n]
        print(f"  {n}: {wt[n-1]!r}  same-text-elsewhere={dup}")
print("\ncommit --mine calls (in transcript order per session):")
for c in cmds: print("  ", *c)
