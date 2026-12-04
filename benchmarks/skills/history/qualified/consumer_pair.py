"""Run one matched follow-up only when the original resource and verification gates permit it."""
import argparse
import json
import os
from pathlib import Path
import random
import sys

sys.path.insert(0,str(Path(__file__).resolve().parent))
from run import qualification, task_cell


def pair(previous, directory, receipts):
    rows = [json.loads(s) for s in previous.read_text().splitlines()]
    if (len(rows) != 8 or len({(r["block"],r["arm"]) for r in rows}) != 8
        or any(r["violations"] or not r["tool_inventory_verified"] or r["final_grade"] is None for r in rows)):
        raise ValueError("missing completed comparison or host qualification")
    phases = [p for r in rows for p in r["phases"]]
    if any(p["tokens"] is None or p["usd"] is None for p in phases) or sum(p["usd"] for p in phases)+1.20 > 4.80:
        raise ValueError("incomplete resource accounting or insufficient budget")
    if not __debug__:
        raise ValueError("assertions required for qualification")
    qualification(receipts)
    directory.mkdir(mode=0o700)
    arms = ["ordinary","caller"]
    random.Random(1136).shuffle(arms)
    for order, arm in enumerate(arms,1):
        row = task_cell(directory,arm,3,order)
        # This inherited flag uses the original standalone participant receipt.
        # Follow-up acceptance is adjudicated against the separately frozen hook and core suites.
        with (directory/"results.jsonl").open("a") as output:
            output.write(json.dumps(row,sort_keys=True)+"\n")
        print(row["run_id"],row["submitted"],row["final_grade"],flush=True)
        if (row["violations"] or not row["tool_inventory_verified"] or row["final_grade"] is None
            or any(p["tokens"] is None or p["usd"] is None for p in row["phases"])):
            break


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("previous","new_directory","receipts"):
        p.add_argument(name,type=Path)
    args = p.parse_args()
    os.umask(0o077)
    pair(args.previous,args.new_directory.resolve(),args.receipts)
