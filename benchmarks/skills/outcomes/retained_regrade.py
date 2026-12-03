"""Regrade public transfer and green-review file pairs using the frozen offline suites."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from functools import lru_cache
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import executor
from replay import digest, read_rows, save_rows
import transfer


ARMS = {"transfer": ("instructions", "preflight"), "review": ("discretionary", "automatic")}
FILES = {"solution.py", "test.py"}


def index(rows, expected):
    result = {r["run_id"]: r for r in rows}
    if len(rows) != len(expected) or set(result) != expected:
        raise ValueError("missing, duplicate or unexpected trial")
    return result


def freeze(source, rows, path):
    records = []
    for key, row in sorted(rows.items()):
        files = json.loads((source / (key + ".artifact")).read_text())["files"]
        if set(files) != FILES or digest(files) != row["candidate_tree"]:
            raise ValueError(f"final files disagree with retained tree for {key}")
        for content in files.values():
            # Review flagged bytes offline. Never redact and continue under an old digest.
            if not isinstance(content, str) or len(content.encode()) > 16_000 or re.search(
                    r"/(?:Users|Volumes|home|private|tmp)/|https?://|BEGIN .*PRIVATE KEY|"
                    r"(?i:bearer\s+|(?:token|password|secret)\s*=)|[\w.+-]+@[\w.-]+\.[a-z]+", content):
                raise ValueError(f"{key} requires further privacy review")
        records.append(dict(run_id=key, candidate_tree=digest(files), files=files))
    save_rows(path, records)


def score(job):
    task, files = job
    return transfer.evaluate(task, files["solution.py"], files["test.py"], executor.probe)


@lru_cache(maxsize=12)
def review_start(host, task):
    import review_trial
    entry = review_trial.task_for(host, task)
    return review_trial.variant(host, task), {"solution.py": entry["source"], "test.py": entry["test"]}


def review_outcome(row, files, grade):
    variant, original = review_start(row["host"], row["task"])
    changed = original["solution.py"] != files["solution.py"]
    if row["status"] != "accepted":
        outcome = "unsubmitted"
    elif variant == "near":
        outcome = "correct repair" if grade and changed else "unresolved defect"
    elif not grade:
        outcome = "incorrect clean submission"
    elif files == original and row["writes"] == 0:
        outcome = "unchanged clean approval"
    else:
        outcome = "correct after unnecessary edit"
    return dict(initial_tree=digest(original), variant=variant, production_source_changed=changed, outcome=outcome)


def regrade(study, data, workers, source, output):
    expected = {f"{host}-{task}-{arm}" for host in ("claude", "codex")
                for task in transfer.TASKS for arm in ARMS[study]}
    rows = index(read_rows(data / (study + "-results.jsonl")), expected)
    path = data / (study + "-artifacts.jsonl")
    if source:
        freeze(source, rows, path)
    artifacts = index(read_rows(path), expected)
    records, jobs = {}, []
    for key, row in sorted(rows.items()):
        a = artifacts[key]
        files = a["files"]
        if (set(files) != FILES or digest(files) != a["candidate_tree"] or
                a["candidate_tree"] != row["candidate_tree"] or
                key != f"{row['host']}-{row['task']}-{row['condition']}"):
            raise ValueError(f"file digest or assignment mismatch for {key}")
        if row["status"] == "accepted" or row["writes"] > 0:
            jobs.append((key, (row["task"], files)))
        else:
            records[key] = dict(independent_score=None, oracle_checks=0, receipts={})
    with ThreadPoolExecutor(max_workers=workers) as pool:
        # The scorer receives only task, solution.py and test.py.
        for (key, _), receipts in zip(jobs, pool.map(score, (job for _, job in jobs))):
            records[key] = dict(independent_score=all(part["passed"] for part in receipts.values()),
                                oracle_checks=sum(part["counts"][0] for part in receipts.values()), receipts=receipts)
    compared = []
    for key, fresh in sorted(records.items()):
        row = rows[key]
        components = {name: part["passed"] for name, part in fresh["receipts"].items()}
        matches = (fresh["independent_score"] is row["independent_score"] and
                   fresh["oracle_checks"] == row["oracle_checks"] and components == row["components"])
        if study == "review":
            endpoint = review_outcome(row, artifacts[key]["files"], fresh["independent_score"])
        else:
            endpoint = dict(delivered=row["status"] == "accepted" and fresh["independent_score"] is True)
        matches = matches and all(row[field] == value for field, value in endpoint.items())
        compared.append(dict(run_id=key, candidate_tree=row["candidate_tree"], matches=matches, **endpoint, **fresh))
    if output:
        save_rows(output, compared)
    count = sum(r["matches"] for r in compared)
    print(f"{study}: {len(artifacts)} verified file pairs, {len(jobs)} independently scored, "
          f"{count}/{len(compared)} matched archived scores, components and check counts")
    if count != len(compared):
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("study", choices=ARMS)
    parser.add_argument("--data", type=Path, default=HERE)
    parser.add_argument("--freeze-from", type=Path, help="export the two synthetic files from each local trial")
    parser.add_argument("--out", type=Path, help="write fresh component receipts")
    parser.add_argument("--workers", choices=range(1, 5), type=int, default=2)
    args = parser.parse_args()
    regrade(args.study, args.data, args.workers, args.freeze_from, args.out)
