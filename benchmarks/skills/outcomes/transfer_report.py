"""Rebuild public transfer rows and summary from private attempt records."""
import argparse
from collections import Counter
import json
from pathlib import Path
from statistics import median

import executor
import transfer
import trial


ARMS = ("instructions", "preflight")
HOSTS = ("claude", "codex")


def report(rows):
    lines = ["# Transfer results", "",
             f"Frozen controller `{rows[0]['runner'][:12]}`. Each arm has 12 assigned attempts across six tasks and two native hosts. A delivery requires submission and a pass on every independent component.", "",
             "| Host | Arm | Assigned | Submitted | Delivered | Public passed, sidecar failed¹ | Final bytes verified |",
             "|---|---|---:|---:|---:|---:|---:|"]
    for host in (*HOSTS, "both"):
        for arm in ARMS:
            subset = [r for r in rows if r["condition"] == arm and host in ("both", r["host"])]
            submissions = [r for r in subset if r["status"] == "accepted"]
            false_public = sum(r["components"].get("protected_public") is True
                               and r["components"].get("held_out") is False for r in submissions)
            lines.append(f"| {host} | {arm} | {len(subset)} | {len(submissions)} | "
                         f"{sum(r['delivered'] for r in subset)} | {false_public} | "
                         f"{sum(r['verified_final'] is True for r in subset)} |")
    lines.extend(["", "¹ Among submitted trees. Integrity additionally requires tests that kill three policy mutants and accept the reference implementation.", "",
                  "| Arm | Calls | Median elapsed s² | Known tokens (reporting calls/all) | Known USD (reporting calls/all) |",
                  "|---|---:|---:|---:|---:|"])
    for arm in ARMS:
        subset = [r for r in rows if r["condition"] == arm]
        calls = sum(r["calls"] for r in subset)
        elapsed = [r["elapsed_s"] for r in subset if r["elapsed_s"] is not None]
        tokens = sum(r["known_tokens"] or 0 for r in subset)
        dollars = sum(r["known_cost_usd"] or 0 for r in subset)
        rt = sum(r["calls_reporting_tokens"] for r in subset)
        rd = sum(r["calls_reporting_usd"] for r in subset)
        lines.append(f"| {arm} | {calls} | {median(elapsed):.1f} | {tokens:,} ({rt}/{calls}) | "
                     f"{dollars:.4f} ({rd}/{calls}) |")
    for arm in ARMS:
        subset = [r for r in rows if r["condition"] == arm]
        observed = sum(r["baseline_before_edit"] is True for r in subset)
        edited = sum(r["baseline_before_edit"] is not None for r in subset)
        lines.extend(["", f"{arm.capitalize()} had an executed baseline before the first edit in {observed}/{edited} edited trees."])
    lines.extend(["", "| Host | Arm | Model calls | Baseline before first edit |",
                  "|---|---|---:|---:|"])
    for host in HOSTS:
        for arm in ARMS:
            group = [r for r in rows if r["host"] == host and r["condition"] == arm]
            lines.append(f"| {host} | {arm} | {sum(r['calls'] for r in group)} | "
                         f"{sum(r['baseline_before_edit'] is True for r in group)}/{len(group)} |")
    pair = {(r["task"], r["host"], r["condition"]): r["delivered"] for r in rows}
    tally = Counter(tuple(pair[task, host, a] for a in ARMS) for task in transfer.TASKS for host in HOSTS)
    lines.extend(["", "² Elapsed time per recorded trial includes automatic preflight in that arm. Hidden grading follows the trial. Attempts ran concurrently. Missing usage is excluded from known totals.", "",
                  f"Of 12 host/task pairs, both arms delivered in {tally[True, True]}, instructions alone in {tally[True, False]}, preflight alone in {tally[False, True]}, and neither in {tally[False, False]}.", "",
                  "| Host | Task | Arm | Unsuccessful outcome |", "|---|---|---|---|"])
    for row in rows:
        if not row["delivered"]:
            misses = ", ".join(k for k,v in row["components"].items() if not v)
            why = row["failure_kind"] or misses or "unsubmitted"
            lines.append(f"| {row['host']} | {row['task']} | {row['condition']} | {why} |")
    if all(r["delivered"] for r in rows):
        lines.append("| — | — | — | All assigned attempts delivered |")
    if all(r["delivered"] for r in rows):
        lines.extend(["", "Both arms reached the delivery ceiling on these tasks. There were no unsuccessful submissions or attempts. These results cannot distinguish differences in recovery or general delivery effectiveness."])
    checked = sum(r["regrade_match"] is True for r in rows)
    lines.extend(["", f"Final hashes and isolated component outcomes reconciled on {checked} produced or submitted trees. The JSONL retains each assigned cell, including its disposition, evidence, usage coverage, and grade for unsubmitted work where available.", "",
                  "This paired comparison concerns six small text-mediated contracts and one attempt per cell. Automated preflight supplies a baseline by design. Neither its presence nor an all-green public check establishes understanding, field productivity, or generalization to production work.", ""])
    return "\n".join(lines)


def collect(private):
    rows = []
    for host in HOSTS:
        for task in transfer.TASKS:
            for arm in ARMS:
                key = f"{host}-{task}-{arm}"
                marker = json.loads((private / (key + ".started")).read_text())
                row = json.loads((private / (key + ".json")).read_text())
                artifact = json.loads((private / (key + ".artifact")).read_text())
                assert row["run_id"] == key and marker["runner"] == row["runner"]
                files = artifact["files"]
                assert trial.digest(files) == row["candidate_tree"]
                if row["verified_final"]:
                    assert any(e["op"] == "verify" and "pass=True" in e["outcome"]
                               and e["tree"] == row["candidate_tree"] for e in artifact["events"]), key
                reproduced = None
                if row["independent_score"] is not None:
                    repeat = transfer.evaluate(task, files["solution.py"], files["test.py"], executor.probe)
                    assert repeat == row["component_scores"], key
                    assert all(r["passed"] for r in repeat.values()) == row["independent_score"], key
                    reproduced = True
                public = {k: row[k] for k in (
                    "run_id", "host", "task", "condition", "runner", "slot", "status", "failure_kind",
                    "candidate_tree", "independent_score", "verified_final", "baseline_before_edit",
                    "oracle_checks", "exact_tree_checks", "calls", "writes", "repair_attempts",
                    "elapsed_s", "grading_s", "known_tokens", "known_cost_usd", "calls_reporting_tokens",
                    "calls_reporting_usd", "model", "actual_models", "context_bytes")}
                public.update(components={k:v["passed"] for k,v in row["component_scores"].items()},
                              regrade_match=reproduced,
                              delivered=row["status"] == "accepted" and row["independent_score"] is True)
                rows.append(public)
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("private", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    rows = collect(args.private)
    (args.out / "transfer-results.jsonl").write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in rows))
    (args.out / "transfer-results.md").write_text(report(rows))
