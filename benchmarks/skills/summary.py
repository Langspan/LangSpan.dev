#!/usr/bin/env python3
"""Compare two skill benchmark runs, such as main and a branch.

Usage: summary.py BEFORE.jsonl AFTER.jsonl

Prints, per case, how many runs passed on each side, then the totals for
trigger cases (expected skill loaded, or none for a near miss) and behavior
cases (every grade met), with the counts behind each rate. For behavior it
also counts runs that met every grade except skill_loaded: a revision
without the skills fails that grade by construction, so only this count
shows whether the agent behaved differently.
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
    conduct = [0, 0]
    for case in sorted(set(before) | set(after)):
        b, a = before.get(case, []), after.get(case, [])
        kind = (b or a)[0]["kind"]
        bp, ap = sum(r["pass"] for r in b), sum(r["pass"] for r in a)
        t = totals[kind]
        t[0] += bp
        t[1] += len(b)
        t[2] += ap
        t[3] += len(a)
        if kind == "behavior":
            for index, attempts in enumerate((b, a)):
                for attempt in attempts:
                    grades = attempt.get("grades", {})
                    if grades and "error" not in attempt:
                        conduct[index] += all(passed for grade, passed in grades.items() if grade != "skill_loaded")
        loaded = sorted({s for r in a for s in r["loaded"]})
        extra = ""
        if kind == "behavior" and a:
            failed = sorted({g for r in a for g, ok in r.get("grades", {}).items() if not ok})
            extra = f"; failed: {', '.join(failed)}" if failed else ""
        errors = sum("error" in r for r in b), sum("error" in r for r in a)
        if any(errors):
            extra += f"; errors before/after: {errors[0]}/{errors[1]}"
        print(f"| {case} | {bp}/{len(b)} | {ap}/{len(a)} | {', '.join(loaded) or 'none'}{extra} |")
    print()
    for kind, (bp, bn, ap, an) in totals.items():
        if bn or an:
            print(f"{kind}: before {bp}/{bn} passed, after {ap}/{an} passed")
            if kind == "behavior":
                print(f"behavior without skill_loaded: before {conduct[0]}/{bn}, after {conduct[1]}/{an}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
