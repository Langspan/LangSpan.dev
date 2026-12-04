"""Summarize realized native attempts; never pool different tasks or host token meters."""
import argparse
from collections import defaultdict
import json
import math
from pathlib import Path


def usage(rows, field):
    known = []
    complete = True
    for row in rows:
        phases = row["phases"]
        if not phases:
            complete = False
        for phase in phases:
            value = phase.get(field)
            if value is None:
                complete = False
                value = phase.get("known_tokens" if field == "tokens" else "known_usd")
                if value is None:
                    continue
            if type(value) not in (float, int) or not math.isfinite(value) or value < 0:
                raise ValueError(f"invalid {field} in {row['run_id']}")
            known.append(value)
    return sum(known) if known else None, complete


def summarize(rows):
    ids = set()
    groups = defaultdict(list)
    for row in rows:
        ident = row["run_id"]
        if ident in ids:
            raise ValueError(f"duplicate run {ident}")
        ids.add(ident)
        if row.get("accepted") is not None and type(row["accepted"]) is not bool:
            raise ValueError(f"invalid acceptance in {ident}")
        if row.get("real_pty"):
            continue  # Different host interface; excluded from the randomized arms.
        groups[row["host"], row["task"], row["arm"]].append(row)

    report = []
    for (host, task, arm), attempts in sorted(groups.items()):
        won = sum(r.get("accepted") is True for r in attempts)
        graded = sum(type(r.get("accepted")) is bool for r in attempts)
        tokens, tokens_complete = usage(attempts, "tokens")
        dollars, dollars_complete = usage(attempts, "usd")
        rate = None
        if graded == len(attempts) and tokens_complete and tokens:
            rate = 1_000_000 * won / tokens
        phases = [p for r in attempts for p in r["phases"]]
        durations = [p.get("elapsed_s") for p in phases]
        elapsed = sum(durations) if phases and all(d is not None for d in durations) else None
        report.append(dict(host=host, task=task, arm=arm, attempts=len(attempts),
                           accepted=won, acceptance_known=graded, participant_seconds=elapsed,
                           final_oracle_scored=sum(type(r.get("final_grade")) is bool for r in attempts),
                           checkpoint_repairs=sum(r.get("checkpoint_repair") is True for r in attempts),
                           intervention_rows=sum(r.get("intervened") is not None for r in attempts),
                           known_interventions=sum(r["intervened"] for r in attempts
                                                   if r.get("intervened") is not None),
                           critical_violation_rows=sum(r.get("violations") is not None for r in attempts),
                           known_violation_entries=sum(len(r["violations"]) for r in attempts
                                                       if r.get("violations") is not None),
                           known_tokens=tokens, tokens_complete=tokens_complete,
                           known_usd=dollars, usd_complete=dollars_complete,
                           accepted_per_million=rate))
    for row in report:
        base = next((r for r in report if r["host"] == row["host"] and
                     r["task"] == row["task"] and r["arm"] == "baseline"), None)
        ratio = None
        if base and base["accepted_per_million"] and row["accepted_per_million"] is not None:
            ratio = row["accepted_per_million"] / base["accepted_per_million"]
        row["ratio_to_baseline"] = ratio
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger", type=Path)
    args = parser.parse_args()
    rows = [json.loads(line) for line in args.ledger.read_text().splitlines() if line.strip()]
    print(json.dumps(summarize(rows), indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
