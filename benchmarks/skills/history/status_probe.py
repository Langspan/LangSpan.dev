"""Trusted controller for status_driver. Pass a command that runs only the driver, isolated."""
import argparse
from collections import Counter
import itertools
import json
import subprocess


def counts_match(actual, expected, *, strict_count_types):
    if strict_count_types and not (isinstance(actual, dict) and all(
            type(n) is int and n >= 0 for n in actual.values())):
        return False
    return actual == expected


def observe(command, *, strict_count_types=False):
    # Include empty, mixed/disjoint owners and long histories with the active count held fixed.
    cases = [[], [(2, "completed")],
             list(itertools.product((1, 7), ("active","completed","expired","invalidated"))),
             [(7, "active")] + [(i % 4, "completed") for i in range(48)],
             [(7, "active")] + [(i % 4, "completed") for i in range(512)]]
    payload = "".join(json.dumps(case) + "\n" for case in cases)
    proc = subprocess.run(command, input=payload, text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=30)
    if proc.returncode:
        raise RuntimeError("driver failed to produce observations")
    replies = [json.loads(line) for line in proc.stdout.splitlines()]
    if len(replies) != len(cases):
        raise RuntimeError("missing observations")
    records = []
    for case, reply in zip(cases, replies):
        wire = reply["outcome"]
        active = wire["state"]["leases"]
        actual = set(active)
        expected = {f"item{i}" for i, (_, status) in enumerate(case) if status == "active"}
        material = True
        for index, (owner, status) in enumerate(case):
            if status != "active":
                continue
            key = f"item{index}"
            fields = dict(lease_id=key, session_id=f"s{owner}", workspace_id="w", paths=[f"{index}.rs"],
                          status="active", generation=1, expires_at_ms=1000)
            record = active.get(key)
            material &= isinstance(record, dict) and all(record.get(k) == v for k, v in fields.items())
        counts = Counter(f"s{owner}" for owner, status in case if status != "active")
        matched = counts_match(wire.get("summary", {}).get("closed_admissions", {}), counts,
                               strict_count_types=strict_count_types)
        records.append(dict(rows=len(case), listed=len(actual), owners_and_counts_match=matched, active_records_match=material,
                            bytes=len(json.dumps(wire, separators=(",", ":")).encode()),
                            passed=actual == expected and matched and material and reply["events"] == 0))
    bounded = records[-1]["bytes"] <= records[-2]["bytes"] + 128
    return dict(cases=records, bounded=bounded, passed=bounded and all(r["passed"] for r in records))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--strict-count-types", action="store_true",
                        help="also require nonnegative JSON integers (post-study sensitivity check)")
    parser.add_argument("command", nargs="+")
    args = parser.parse_args()
    result = observe(args.command, strict_count_types=args.strict_count_types)
    print(json.dumps(result, sort_keys=True))
    raise SystemExit(0 if result["passed"] else 1)
