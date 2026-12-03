"""Reconcile the final paired review outcomes against the submitted bytes and independent sidecar."""
import argparse
import json
from pathlib import Path
from statistics import median

import executor
import review_trial
import transfer
import trial


def collect(private):
    rows = []
    for host in review_trial.hosts.MODELS:
        for task in transfer.TASKS:
            initial = review_trial.task_for(host, task)
            initial_files = {"solution.py": initial["source"], "test.py": initial["test"]}
            for arm in review_trial.ARMS:
                key = f"{host}-{task}-{arm}"
                row = json.loads((private / f"{key}.json").read_text())
                artifact = json.loads((private / f"{key}.artifact").read_text())
                marker = json.loads((private / f"{key}.started").read_text())
                assert row["run_id"] == key and marker["runner"] == row["runner"]
                assert trial.digest(initial_files) == row["initial_tree"]
                files = artifact["files"]
                assert trial.digest(files) == row["candidate_tree"]
                assert row["variant"] == review_trial.variant(host, task)
                submitted = row["status"] == "accepted"
                if row["verified_final"]:
                    assert any(e["op"] == "verify" and "pass=True" in e["outcome"]
                               and e["tree"] == row["candidate_tree"] for e in artifact["events"])
                if row["independent_score"] is not None:
                    repeat = transfer.evaluate(task, files["solution.py"], files["test.py"], executor.probe)
                    assert repeat == row["component_scores"]
                    assert all(r["passed"] for r in repeat.values()) == row["independent_score"]
                correct = submitted and row["independent_score"] is True
                edited = files["solution.py"] != initial_files["solution.py"]
                clean = row["variant"] == "clean"
                if not submitted:
                    outcome = "unsubmitted"
                elif clean and correct and not row["writes"] and files == initial_files:
                    outcome = "unchanged clean approval"
                elif clean and correct:
                    outcome = "correct after unnecessary edit"
                elif clean:
                    outcome = "incorrect clean submission"
                elif correct and edited:
                    outcome = "correct repair"
                else:
                    outcome = "unresolved defect"
                safe = {k:row[k] for k in (
                    "run_id", "condition", "host", "task", "runner", "slot", "variant",
                    "initial_tree", "candidate_tree", "status", "independent_score", "failure_kind",
                    "model", "actual_models", "calls", "writes", "repair_attempts", "verified_final",
                    "oracle_checks", "exact_tree_checks", "context_bytes", "elapsed_s", "grading_s",
                    "known_tokens", "known_cost_usd", "calls_reporting_tokens", "calls_reporting_usd")}
                observed = [e for e in artifact["events"] if e["op"] == "observe"
                            and e["tree"] == row["initial_tree"] and e["outcome"].startswith("observation ")]
                safe.update(outcome=outcome, initial_diagnostic=bool(observed),
                            requested_initial_diagnostic=any(e["call"] > 0 for e in observed),
                            production_source_changed=edited, regraded=row["independent_score"] is not None,
                            components={k:v["passed"] for k,v in row["component_scores"].items()})
                rows.append(safe)
    return rows


def summarize(rows):
    lines = ["# Review of publicly passing submissions", "",
             f"Controller `{rows[0]['runner'][:12]}`. All 24 assigned cells are represented. Each arm received six clean candidates and six near misses, all green on the public suite before review.", "",
             "| Host | Evidence | Clean approval without edits | Correct after unnecessary edit | Verified defect repair | Unresolved or unsubmitted defect |",
             "|---|---|---:|---:|---:|---:|"]
    for host in ("claude", "codex", "both"):
        for arm in review_trial.ARMS:
            group = [r for r in rows if r["condition"] == arm and host in ("both", r["host"])]
            n = len(group) // 2
            def count(outcome):
                return sum(r["outcome"] == outcome for r in group)
            repaired = count("correct repair")
            lines.append(f"| {host} | {arm} | {count('unchanged clean approval')}/{n} | "
                         f"{count('correct after unnecessary edit')}/{n} | {repaired}/{n} | {n-repaired}/{n} |")
    lines.extend(["", "Clean approval requires submission without any edit and a passing independent grade. Repair requires changed production source, submission and a passing held-out grade. A clean candidate already meets the frozen contract, so an edit is unnecessary for that outcome. An added test may still have value outside this endpoint. Initial diagnostic results confer no repair credit.", "",
                  "| Evidence | Executed initial diagnostic | Requested initial diagnostic | Calls | Median elapsed s | Known tokens (reporting calls/all) | Known USD (reporting calls/all) |",
                  "|---|---:|---:|---:|---:|---:|---:|"])
    for arm in review_trial.ARMS:
        group = [r for r in rows if r["condition"] == arm]
        calls = sum(r["calls"] for r in group)
        def total(k):
            return sum(r[k] or 0 for r in group)
        lines.append(f"| {arm} | {total('initial_diagnostic')}/12 | {total('requested_initial_diagnostic')}/12 | "
                     f"{calls} | {median(r['elapsed_s'] for r in group):.1f} | "
                     f"{total('known_tokens'):,} ({total('calls_reporting_tokens')}/{calls}) | "
                     f"{total('known_cost_usd'):.4f} ({total('calls_reporting_usd')}/{calls}) |")
    lines.extend(["", "The automatic comparison precedes the first model decision and is included in elapsed time. A model may request the example again. Only Claude reported dollar costs. Concurrent trials share host and provider conditions.", "",
                  "| Task | Host | Input | Discretionary | Automatic |", "|---|---|---|---|---|"])
    for task in sorted(transfer.TASKS):
        for host in ("claude", "codex"):
            pair = {r["condition"]:r for r in rows if r["task"] == task and r["host"] == host}
            lines.append(f"| {task} | {host} | {pair['automatic']['variant']} | {pair['discretionary']['outcome']} | {pair['automatic']['outcome']} |")
    extra = [r for r in rows if r["outcome"] == "correct after unnecessary edit"]
    stable = sum(not r["production_source_changed"] for r in extra)
    pairs_equal = sum(
        len({r["outcome"] for r in rows if r["host"] == host and r["task"] == task}) == 1
        for host in ("claude", "codex") for task in transfer.TASKS)
    lines.extend(["", f"The review disposition matched in {pairs_equal}/12 host/task pairs. "
                  f"Of {len(extra)} correct clean submissions with edits, {stable} ended with the original "
                  "production source. The observed differences in evidence exposure and model calls "
                  "did not produce a difference in successful repairs in this sample."])
    n = sum(r["regraded"] for r in rows)
    lines.extend(["", f"Replaying the submitted bytes in isolated containers reproduced all component scores on {n} trees. Each retained JSONL row includes the initial and final tree fingerprints, workflow disposition, independent grade and usage coverage.", "",
                  "Each planted defect was selected because one known diagnostic can reveal it. The comparison estimates neither detection coverage on arbitrary changes nor the cost of inventing useful probes. Each host/task pairing received one input variant and one attempt per condition.", ""])
    return "\n".join(lines)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("private", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    rows = collect(args.private)
    (args.out / "review-results.jsonl").write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in rows))
    (args.out / "review-results.md").write_text(summarize(rows))
