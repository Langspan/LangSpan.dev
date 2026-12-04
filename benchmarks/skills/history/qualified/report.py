"""Report realized denominators without dropping interrupted sessions or inventing costs."""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from efficiency import summarize


def report(rows):
    groups = summarize(rows)
    for g in groups:
        cells = [r for r in rows if (r["host"],r["task"],r["arm"]) == (g["host"],g["task"],g["arm"])]
        g["submitted"] = sum(r["submitted"] for r in cells)
        g["passing_artifacts"] = sum(r["final_grade"] is True for r in cells)
        g["submitted_passing_artifacts"] = sum(r["submitted"] and r["final_grade"] is True for r in cells)
        g["submitted_passing_artifacts_per_million"] = (
            1_000_000 * g["submitted_passing_artifacts"] / g["known_tokens"]
            if g["tokens_complete"] and g["known_tokens"] and g["final_oracle_scored"] == len(cells)
            else None)
        g["participant_verified_final_artifacts"] = sum(r["positive_cases_at_final_patch"] > 0 for r in cells)
        g["blocks"] = sorted(r["block"] for r in cells)
    # With early stops, a rate can be estimable while its comparison is unmatched.
    baseline = next((g for g in groups if g["arm"] == "baseline"), None)
    for g in groups:
        if not baseline or g["blocks"] != baseline["blocks"]:
            g["ratio_to_baseline"] = None
    return groups


if __name__ == "__main__":
    rows = [json.loads(line) for line in Path(sys.argv[1]).read_text().splitlines() if line.strip()]
    print(json.dumps(report(rows), indent=2, allow_nan=False))
