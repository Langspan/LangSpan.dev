#!/usr/bin/env python3
"""Compare two skill benchmark runs, such as main and a branch.

Usage: summary.py BEFORE.jsonl AFTER.jsonl

Prints, per case, how many runs passed on each side, then the totals for
trigger cases (expected skill loaded, or none for a near miss) and behavior
cases (every grade met), with the counts behind each rate.
"""

import json
import sys
from collections import defaultdict


def load(path):
    rows = defaultdict(list)
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.strip():
                r = json.loads(line)
                rows[r["case"]].append(r)
    return rows


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    before, after = load(argv[0]), load(argv[1])
    print("| Case | Before | After | Loaded after |")
    print("| --- | --- | --- | --- |")
    totals = {k: [0, 0, 0, 0] for k in ("trigger", "behavior")}
    for case in sorted(set(before) | set(after)):
        b, a = before.get(case, []), after.get(case, [])
        kind = (b or a)[0]["kind"]
        bp, ap = sum(r["pass"] for r in b), sum(r["pass"] for r in a)
        t = totals[kind]
        t[0] += bp
        t[1] += len(b)
        t[2] += ap
        t[3] += len(a)
        loaded = sorted({s for r in a for s in r["loaded"]})
        extra = ""
        if kind == "behavior" and a:
            failed = sorted({g for r in a for g, ok in r["grades"].items() if not ok})
            extra = f"; failed: {', '.join(failed)}" if failed else ""
        print(f"| {case} | {bp}/{len(b)} | {ap}/{len(a)} | {', '.join(loaded) or 'none'}{extra} |")
    print()
    for kind, (bp, bn, ap, an) in totals.items():
        if bn or an:
            print(f"{kind}: before {bp}/{bn} passed, after {ap}/{an} passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
