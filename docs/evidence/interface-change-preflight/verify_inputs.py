"""Check the frozen study's ordered tasks, anchors and oracles against upstream Git."""

import argparse
import json
from pathlib import Path
import re
import subprocess

PIN = "f7bc831e4eff08b9652acd893553824636ae3985"
PROTOCOL = Path(__file__).resolve().parents[1] / "interface-change-prereg/README.md"


def upstream_rows(repo, path):
    contents = subprocess.check_output(["git", "-C", repo, "show", f"{PIN}:{path}"])
    return [json.loads(line) for line in contents.splitlines()]


def verify(repo):
    protocol = PROTOCOL.read_text(encoding="utf-8")
    ordered = re.findall(r"^\d+\. `([a-z0-9_]+)`$", protocol, re.MULTILINE)
    tasks = upstream_rows(repo, "results/realstale_batch.jsonl")
    pairs = {row["id"]: row for row in upstream_rows(repo, "instances/django.jsonl")}
    if len(set(ordered)) != 36 or ordered != [t["id"] for t in tasks]:
        raise ValueError("the protocol and pinned upstream task order differ")
    rows = {}
    for line in protocol.splitlines():
        if re.match(r"^\| \d+ \|", line):
            helper, module, _, pair, base, _, oracle = re.findall(r"`([^`]+)`", line)
            rows[helper] = (module, pair, base, oracle)
    for task in tasks:
        module, _, helper = task["symbol"].rpartition(".")
        pair = task["anchored_to_pair"]
        expected = (module.replace(".", "/") + ".py", pair,
                    pairs[pair]["base_commit"], task["oracle_test"])
        if rows.get(helper) != expected:
            raise ValueError(f"{task['id']}: module, anchor, base or oracle differs")
    print(f"Verified {len(tasks)} ordered tasks and {len(rows)} helper rows at {PIN}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream", help="local STALE-bench checkout containing the pinned commit")
    verify(parser.parse_args().upstream)
