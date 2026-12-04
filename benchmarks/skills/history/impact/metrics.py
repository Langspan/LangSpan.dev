"""Summarize each enrolled attempt; never pool blocks with different execution policies."""
import argparse
import json
from pathlib import Path


def summarize(rows):
    seen = set()
    results = []
    for r in rows:
        if r["run_id"] in seen:
            raise ValueError("duplicate attempt")
        seen.add(r["run_id"])
        phases = r["phases"]
        def total(key):
            values = [p[key] for p in phases]
            return sum(values) if values and all(v is not None for v in values) else None
        paths = r["discovery"]["observed_paths"]
        results.append(dict(run_id=r["run_id"],block=r["block"],arm=r["arm"],host_submitted=r["submitted"],
            status_pass=r["final_grade"],lifecycle_pass=r["lifecycle"]["passed"],
            original_rust_cases=sum(s["executed_passing"] for s in r["frozen_rust"]["suites"].values()),
            participant_final_cases=r["positive_cases_at_final_patch"],
            eligible_before_review=r["eligible_before_source_review"],
            hook_named_before_edit=paths["tests/hook.rs"]["named_in_command"],
            mcp_named_before_edit=paths["tests/mcp.rs"]["named_in_command"],
            touched_paths=len(r["changed_paths"]),repair_phase=r["checkpoint_repair"],
            later_phase_tokens=sum(p["tokens"] for p in phases[1:]) if all(p["tokens"] is not None for p in phases[1:]) else None,
            tokens=total("tokens"),usd=total("usd"),participant_seconds=total("elapsed_s"),
            initial_tools=phases[0]["tools"],human_interventions=r["intervened"]))
    return results


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger",nargs="+",type=Path)
    args=parser.parse_args()
    rows=[json.loads(s) for p in args.ledger for s in p.read_text().splitlines() if s.strip()]
    print(json.dumps(summarize(rows),indent=2,allow_nan=False))
