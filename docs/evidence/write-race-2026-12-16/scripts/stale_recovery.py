"""For each denied_stale PreToolUse: did the same session later get an admitted Edit/Write on that file?
Usage: stale_recovery.py TRIAL_DIR...   Prints per trial: stale=N recovered=M unrecovered=[session file]."""
import json, sys, glob, os
tot = [0, 0]
for d in sys.argv[1:]:
    ev = []
    for f in glob.glob(d + "/hooks-s*.jsonl"):
        s = os.path.basename(f)[6:-6]
        for l in open(f):
            e = json.loads(l)
            if e.get("event") != "PreToolUse" or e.get("tool") not in ("Edit", "Write", "MultiEdit"): continue
            cov = "?"
            for x in (e.get("stderr") or "").splitlines():
                try: cov = json.loads(x).get("coverage", "?")
                except ValueError: pass
            ev.append((e["at"], s, e.get("file_path"), cov))
    ev.sort(); stale = [x for x in ev if x[3] == "denied_stale"]; bad = []
    for at, s, p, _ in stale:
        if not any(a > at and s2 == s and p2 == p and c == "admitted" for a, s2, p2, c in ev): bad.append((s, p))
    tot[0] += len(stale); tot[1] += len(stale) - len(bad)
    if stale: print(f"{os.path.basename(d.rstrip('/'))} stale={len(stale)} recovered={len(stale)-len(bad)}" + (f" UNRECOVERED={bad}" if bad else ""))
print(f"total stale={tot[0]} recovered={tot[1]}")
