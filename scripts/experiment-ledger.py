#!/usr/bin/env python3
"""Keep the ledger of an improvement loop: every trial, kept or rejected.

  experiment-ledger.py add --file F --hypothesis TEXT --revision REV
                           --command CMD --metric NAME=VALUE [--metric ...]
                           --verdict kept|rejected|crashed [--note TEXT]
  experiment-ledger.py show --file F

The ledger is one JSON object per line, appended and never rewritten, so a
rejected trial stays visible. Keep it outside the repository's tracked files,
such as in the target directory, and attach it to the pull request.
"""

import argparse
import datetime
import json
import sys


def main(argv):
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    add = sub.add_parser("add")
    add.add_argument("--file", required=True)
    add.add_argument("--hypothesis", required=True)
    add.add_argument("--revision", required=True)
    add.add_argument("--command", required=True)
    add.add_argument("--metric", action="append", default=[])
    add.add_argument("--verdict", required=True, choices=["kept", "rejected", "crashed"])
    add.add_argument("--note", default="")
    show = sub.add_parser("show")
    show.add_argument("--file", required=True)
    args = ap.parse_args(argv)
    if args.cmd == "add":
        metrics = {}
        for m in args.metric:
            name, sep, value = m.partition("=")
            if not sep:
                ap.error(f"--metric takes NAME=VALUE: {m}")
            metrics[name] = value
        if not metrics:
            ap.error("record at least one --metric")
        row = {
            "at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "hypothesis": args.hypothesis, "revision": args.revision, "command": args.command,
            "metrics": metrics, "verdict": args.verdict, "note": args.note,
        }
        with open(args.file, "a", encoding="utf-8") as f:
            f.write(json.dumps(row) + "\n")
        return 0
    rows = [json.loads(l) for l in open(args.file, encoding="utf-8") if l.strip()]
    for n, r in enumerate(rows, 1):
        metrics = " ".join(f"{k}={v}" for k, v in r["metrics"].items())
        print(f"{n:3} {r['verdict']:8} {r['revision'][:10]:10} {metrics}  {r['hypothesis']}")
    kept = sum(r["verdict"] == "kept" for r in rows)
    print(f"{len(rows)} trials, {kept} kept, {len(rows) - kept} rejected or crashed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
