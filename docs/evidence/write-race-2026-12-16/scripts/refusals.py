"""What agents were told when a hook held or refused a write, and the coverage values seen.
Flags any reason that is raw JSON. Usage: refusals.py TRIAL_DIR"""
import json, sys, glob, collections
cov = collections.Counter(); out = set()
for f in glob.glob(sys.argv[1] + "/hooks-s*.jsonl"):
    for l in open(f):
        e = json.loads(l)
        if e.get("event") != "PreToolUse": continue
        for x in (e.get("stderr") or "").splitlines():
            try: cov[json.loads(x).get("coverage", "?")] += 1
            except ValueError: pass
        reason = None
        try:
            h = json.loads(e.get("stdout") or "{}").get("hookSpecificOutput", {})
            if h.get("permissionDecision") in ("deny", "ask"): reason = h.get("permissionDecisionReason", "")
        except ValueError: pass
        if e.get("exit_code") == 2: reason = e.get("stderr", "")
        if reason is not None:
            raw = reason.strip().startswith("{")
            out.add(("RAW-JSON " if raw else "") + reason.replace("\n", " | ")[:220])
print("coverage", dict(cov))
for r in sorted(out): print("refusal:", r)
