"""Compare pre-edit consumer evidence under the same protected grading and repair budget."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE))
sys.path.insert(0,str(HERE.parent/"qualified"))
from accept import evaluate, ORIGINAL, FIXED
from discovery import classify
from run import task_cell, qualification
from verification_replay import replay


def enroll(calibrations):
    qualification(HERE.parent/"qualified/controls")
    status = json.loads((HERE/"known-status.json").read_text())
    controls = [json.loads(s) for s in calibrations.read_text().splitlines()]
    empty = hashlib.sha256(b"").hexdigest()
    for rev in (ORIGINAL,FIXED):
        if not any(c["revision"]==rev and c["patch_sha256"]==empty and c["scope"]=="final"
                   and len(c["checks"])>=5 and c["passed"] is True for c in controls):
            raise ValueError("missing positive lifecycle control")
    if not status["passed"] or len(status["cases"])!=5:
        raise ValueError("known fixed status did not pass")
    if not any(c["passed"] is False and c["patch_sha256"].startswith("e252dc62")
               for c in controls):
        raise ValueError("missing protected negative control")


def run(study, calibrations):
    if not __debug__:
        raise ValueError("qualification assertions required")
    enroll(calibrations)
    study.mkdir(mode=0o700)
    evidence = (HERE/"preedit-cue.txt").read_text().strip()
    arms = ["ordinary-impact","consumer-evidence"]
    random.Random(1137).shuffle(arms)
    def public(patch):
        summary = evaluate(ORIGINAL,patch,hashlib.sha256(patch).hexdigest(),"public")
        if summary["passed"] is not None and set(summary["checks"])!={"expiry","restart"}:
            raise ValueError("unexpected public contract")
        return summary
    order = 0
    for block in (1,2):
        for arm in arms:
            order += 1
            row = task_cell(study,arm,block,order,foreground_only=True,consumer_check=public,
                           consumer_cue=evidence if arm=="consumer-evidence" else "")
            cell = study/row["run_id"]
            # Persist the actual host outcome before starting any independent rebuild.
            (cell/"attempt.json").write_text(json.dumps(row))
            patch = (cell/"candidate.patch").read_bytes()
            row["lifecycle"] = evaluate(ORIGINAL,patch,row["patch_sha256"],"final")
            row["frozen_rust"] = replay(ORIGINAL,patch)
            row["discovery"] = classify(json.loads((cell/"events-0.json").read_text()))
            row["cue_sha256"] = hashlib.sha256(evidence.encode()).hexdigest() if arm=="consumer-evidence" else None
            row["eligible_before_source_review"] = (
                row["accepted"] is True and row["lifecycle"]["passed"] is True and row["frozen_rust"]["passed"])
            with (study/"results.jsonl").open("a") as out:
                out.write(json.dumps(row,sort_keys=True)+"\n")
            print(row["run_id"],row["submitted"],row["final_grade"],row["lifecycle"]["passed"],
                  row["eligible_before_source_review"],flush=True)
            if (row["violations"] or not row["tool_inventory_verified"] or row["final_grade"] is None
                    or row["lifecycle"]["passed"] is None or
                    (row["proposal_check"] is not None and row["proposal_check"]["passed"] is None) or
                    any(p["tokens"] is None or p["usd"] is None for p in row["phases"])):
                print("Enrollment stopped under the frozen host, resource and oracle rules.",flush=True)
                return
        arms.reverse()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("private_directory",type=Path)
    parser.add_argument("calibrations",type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    run(args.private_directory.resolve(),args.calibrations)
