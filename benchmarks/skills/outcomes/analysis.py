"""Summarize the preregistered engineering outcomes pilot. Accepts one final row per cell."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path

HOSTS = ("claude", "codex")
TASKS = ("performance", "concurrency", "integrity", "architecture", "interaction", "regression")
CONDITIONS = ("instructions", "skills", "checkpoints", "independent")
COUNTS = ("exact_tree_checks", "total_tokens", "repair_attempts", "human_interventions",
          "calls", "writes", "context_bytes")
MEASURES = (*COUNTS, "elapsed_s", "cost_usd")
FLAGS = ("independent_score", "verified_final", "baseline_before_edit")


def load(paths):
    cells = {}
    ids = set()
    for path in paths:
        for line_no, line in enumerate(path.read_text().splitlines(), 1):
            if not line.strip():
                continue
            row = json.loads(line)
            key = row["host"], row["task"], row["condition"]
            where = f"{path.name} line {line_no}"
            if key[0] not in HOSTS or key[1] not in TASKS or key[2] not in CONDITIONS:
                raise ValueError(f"{where}: unknown assignment")
            if key in cells or not row.get("run_id") or row["run_id"] in ids:
                raise ValueError(f"{where}: duplicate assignment or missing/duplicate run ID")
            if row["status"] not in ("accepted", "rejected", "inconclusive"):
                raise ValueError(f"{where}: unknown disposition")
            for field in FLAGS:
                if row.get(field) is not None and type(row[field]) is not bool:
                    raise ValueError(f"{where}: invalid {field}")
            for field in MEASURES:
                value = row.get(field)
                if value is None:
                    continue
                expected_types = (int,) if field in COUNTS else (int, float)
                if type(value) not in expected_types or not math.isfinite(value) or value < 0:
                    raise ValueError(f"{where}: invalid {field}")
            if row.get("verified_final") is True and not row.get("candidate_tree"):
                raise ValueError(f"{where}: verified final tree lacks an identity")
            cells[key] = row
            ids.add(row["run_id"])
    return cells


def flag(value):
    return "unknown" if value is None else "pass" if value else "fail"


def partial_usage(rows, total, subtotal):
    observed = [row[subtotal] for row in rows if row.get(total) is None and row.get(subtotal) is not None]
    return {"cells": len(observed), "observed_sum": sum(observed) if observed else None}


def group(rows):
    dispositions = Counter(row["status"] for row in rows)
    independent = Counter(flag(row.get("independent_score")) for row in rows)
    dispositions["unrun"] = len(TASKS) - len(rows)
    cross = Counter((row["status"], flag(row.get("independent_score"))) for row in rows)
    measurements = {}
    for field in MEASURES:
        observed = [row[field] for row in rows if row.get(field) is not None]
        measurements[field] = {"known": len(observed), "sum": sum(observed) if observed else None}
    per_pass = {}
    for field in ("total_tokens", "cost_usd"):
        measurement = measurements[field]
        complete = measurement["known"] == len(TASKS) and not independent["unknown"]
        per_pass[field] = measurement["sum"] / independent["pass"] if complete and independent["pass"] else None
    return {
        "assigned": len(TASKS), "disposition": dict(dispositions), "independent_score": dict(independent),
        "disposition_by_score": {k: dict((s, n) for (d, s), n in cross.items() if d == k)
                                 for k in dispositions if k != "unrun"},
        "failures": dict(Counter(row["failure_kind"] for row in rows if row.get("failure_kind"))),
        "baseline_before_edit": dict(Counter(flag(row.get("baseline_before_edit")) for row in rows)),
        "verified_final": dict(Counter(flag(row.get("verified_final")) for row in rows)),
        "measurements": measurements, "per_independent_pass": per_pass,
        "partial_usage": {field: partial_usage(rows, total, field) for total, field in
                          (("total_tokens", "known_tokens"), ("cost_usd", "known_cost_usd"))},
    }


def compare(cells, host, first, second):
    outcomes = {}
    for task in TASKS:
        earlier = cells.get((host, task, first), {}).get("independent_score")
        later = cells.get((host, task, second), {}).get("independent_score")
        if earlier is None or later is None:
            outcomes[task] = "missing"
        elif earlier == later:
            outcomes[task] = "unchanged"
        else:
            outcomes[task] = "improved" if later else "worsened"
    counts = Counter(outcomes.values())
    return {"tasks": outcomes, "counts": dict(counts),
            "replicate": not counts["missing"] and bool(counts["improved"]) and not counts["worsened"]}


def analyze(cells):
    groups, comparisons, assignments = {}, {}, []
    for host in HOSTS:
        groups[host] = {}
        comparisons[host] = {}
        for condition in CONDITIONS:
            rows = []
            for task in TASKS:
                row = cells.get((host, task, condition))
                data = {"host": host, "task": task, "condition": condition, "status": "unrun"}
                if row is not None:
                    rows.append(row)
                    fields = ("run_id", "model", "status", "failure_kind", "candidate_tree", "actual_models", "runner", "slot", "oracle_checks",
                              "known_tokens", "known_cost_usd", "grading_s", *FLAGS, *MEASURES)
                    data.update({field: row.get(field) for field in fields})
                assignments.append(data)
            groups[host][condition] = group(rows)
        for first, second in zip(CONDITIONS, CONDITIONS[1:]):
            comparisons[host][f"{first} to {second}"] = compare(cells, host, first, second)
    return {"assigned": len(assignments), "recorded": len(cells), "groups": groups,
            "comparisons": comparisons, "cells": assignments}


def display(value):
    if value is None:
        return "—"
    if isinstance(value, float):
        return f"{value:.6g}"
    return str(value)


def markdown(report):
    print(f"Recorded {report['recorded']} of {report['assigned']} assigned cells. A dash indicates an unavailable measurement.")
    print("\n| Host | Condition | Accepted | Rejected | Inconclusive | Unrun | Hidden pass / scored | Tokens / hidden pass | USD / hidden pass |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for host, groups in report["groups"].items():
        for condition, data in groups.items():
            d, h, cost = data["disposition"], data["independent_score"], data["per_independent_pass"]
            n_pass = h.get("pass", 0)
            counts = [d.get(k, 0) for k in ("accepted", "rejected", "inconclusive", "unrun")]
            print("|", " | ".join(map(display, (host, condition, *counts,
                  f"{n_pass} / {n_pass + h.get('fail', 0)}", cost["total_tokens"], cost["cost_usd"]))), "|")
    print("\nKnown subtotals show the number of measured cells out of six in parentheses.")
    print("\n| Host | Condition | Seconds | Tokens | USD | Calls | Writes | Repairs | Human interventions | Context bytes |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    costs = ("elapsed_s", "total_tokens", "cost_usd", "calls", "writes", "repair_attempts",
             "human_interventions", "context_bytes")
    for host, groups in report["groups"].items():
        for condition, data in groups.items():
            measured = (data["measurements"][field] for field in costs)
            entries = [f"{display(m['sum'])} ({m['known']}/6)" for m in measured]
            print("|", " | ".join([host, condition, *entries]), "|")
    print("\n| Host | Contrast | Improved | Worsened | Unchanged | Missing | Flag for replication |")
    print("| --- | --- | ---: | ---: | ---: | ---: | --- |")
    for host, contrasts in report["comparisons"].items():
        for label, data in contrasts.items():
            counts = (data["counts"].get(k, 0) for k in ("improved", "worsened", "unchanged", "missing"))
            print("|", " | ".join(map(display, (host, label, *counts, "yes" if data["replicate"] else "no"))), "|")
    print("\n| Host | Task | Condition | Disposition | Failure kind | Hidden | Baseline before edit | Final verified | Exact-tree checks | Repairs | Interventions | Calls | Seconds | Tokens | USD |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    fields = ("host", "task", "condition", "status", "failure_kind", "independent_score", "baseline_before_edit", "verified_final",
              "exact_tree_checks", "repair_attempts", "human_interventions", "calls", "elapsed_s", "total_tokens", "cost_usd")
    for row in report["cells"]:
        print("|", " | ".join(display(row.get(k)) for k in fields), "|")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rows", type=Path, nargs="+")
    parser.add_argument("--json", action="store_true", help="write all measurements, denominators and assigned cells")
    args = parser.parse_args()
    result = analyze(load(args.rows))
    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        markdown(result)
