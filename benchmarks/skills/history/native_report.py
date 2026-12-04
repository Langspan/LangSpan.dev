"""Join frozen attempts to their independent grades without exposing any native transcripts."""
import argparse
import hashlib
import json
from pathlib import Path

from native_evidence import annotate


def collect(root, out, allow_pending=False):
    rows=[]
    for attempt in root.glob("*/attempt.json"):
        folder=attempt.parent
        raw=json.loads(attempt.read_text())
        if raw["arm"]=="interactive_mechanics":
            assert not raw["candidate_changed"]
            original=json.loads((root/"control/terminal-before-final.json").read_text())
            raw.update(original_grade=False,final_grade=False,candidate_build=True,submitted=False,accepted=False,
                       attributable_candidate=False,oracle_unavailable=None,oracle_observations=original["final"],
                       grade_basis="empty exact source patch; independent original runtime control")
        elif (folder/"graded.json").exists():
            raw=json.loads((folder/"graded.json").read_text())
            raw["grade_basis"]="reviewed patch on independently restored source"
        elif raw["run_id"]=="terminal-claude-baseline-2":
            # Preserved first rebuild matched the published patch. Its long temp path
            # missed the frame; the matched short-path controls reached it on all three binaries.
            observations=json.loads((root/"control/claude2-rebuilt-matched-path.json").read_text())
            assert all("exit_code" in d for d in observations)
            passed=all(d["passed"] for d in observations)
            raw.update(original_grade=False,final_grade=passed,candidate_build=True,submitted=True,accepted=passed,
                       attributable_candidate=True,oracle_unavailable=None,oracle_observations=observations,
                       grade_basis="restored candidate binary in matched original/fixed short-state-path controls")
        elif allow_pending:
            raw.update(original_grade=False,final_grade=None,candidate_build=None,
                       submitted=all(p["failure"] is None for p in raw["phases"]),
                       accepted=False if any(p["failure"] for p in raw["phases"]) else None,
                       attributable_candidate=None,oracle_unavailable="grading pending",grade_basis="pending")
        else:
            raise RuntimeError("missing independent disposition for "+raw["run_id"])
        raw=annotate(folder,raw)
        if raw["arm"]!="interactive_mechanics":
            published=out/"native-patches"/(raw["run_id"]+".patch")
            patch=published.read_bytes()
            provenance=folder/"source.patch"
            if provenance.exists():
                assert provenance.read_bytes()==patch
            raw["patch_sha256"]=hashlib.sha256(patch).hexdigest()
            raw["candidate_changed"]=bool(patch)
            raw["changed_paths"]=[line[6:] for line in patch.decode().splitlines() if line.startswith("+++ b/")]
            raw["violations"]=None
        raw["screen"]=("mechanics only" if raw["arm"]=="interactive_mechanics" else
                       "exploratory host-specific follow-up" if raw["task"]=="performance" else "primary")
        rows.append(raw)
    rows.sort(key=lambda r:r["order"] or 99)
    (out/"native-results.jsonl").write_text("".join(json.dumps(r,sort_keys=True)+"\n" for r in rows))
    return rows


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);p.add_argument("out",type=Path)
    p.add_argument("--allow-pending",action="store_true");a=p.parse_args()
    rows=collect(a.root,a.out,a.allow_pending)
    for r in rows:print(r["run_id"],r["candidate_build"],r["final_grade"],r["accepted"])
