"""Export synthetic study artifacts and repeat the fixed primary oracle without host/model calls."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import random
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import executor
import fixtures

ARMS = ("instructions", "skills", "checkpoints", "independent")
HOSTS = ("claude", "codex")
METRICS = """run_id host task condition model actual_models status failure_kind candidate_tree
independent_score oracle_checks oracle_reason exact_tree_checks verified_final baseline_before_edit
writes calls repair_attempts human_interventions context_bytes total_tokens cost_usd known_tokens
calls_reporting_tokens calls_reporting_usd known_cost_usd elapsed_s grading_s runner slot""".split()
HERE = Path(__file__).resolve().parent
DEFAULT_DATA = HERE / "results" / "2026-12-03"


def digest(files):
    payload = json.dumps(files, ensure_ascii=False, sort_keys=True).encode()
    return hashlib.sha256(payload).hexdigest()


def read_rows(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def save_rows(path, rows):
    path.write_text("".join(json.dumps(row, sort_keys=True, ensure_ascii=False) + "\n" for row in rows))


def event_kind(outcome):
    # Diagnostic stdout may contain arbitrary text. Retain the action and its outcome
    # category, never a shell transcript, host message, absolute path or raw diagnostic.
    if outcome.startswith("observation "):
        return "observed"
    if outcome.startswith("development suite "):
        if outcome.endswith("pass=True"):
            return "passed"
        if outcome.endswith("pass=False"):
            return "failed"
    safe = {"written", "submitted", "identical bytes", "invalid write", "unknown action",
            "first write refused until original behavior has been observed", "diagnostic errored",
            "submission refused until final bytes pass the frozen public suite",
            "inconclusive baseline: a nonempty diagnostic and executed tests are required"}
    if outcome not in safe:
        raise ValueError("unknown event outcome; review before publishing")
    return outcome


def public_event(event):
    result = dict(call=event["call"], op=event["op"], tree=event["tree"], outcome=event_kind(event["outcome"]))
    if event["op"] == "verify":
        match = re.fullmatch(r"development suite (.+); frozen public suite (.+); pass=(True|False)", event["outcome"])
        if not match:
            raise ValueError("unrecognized public test report")
        for field, data in zip(("development_counts", "frozen_counts"), match.groups()[:2]):
            if data == "suite errored":
                result[field] = None
            else:
                counters = json.loads(data)
                if not isinstance(counters, list) or len(counters) != 6 or not all(type(x) is int and x >= 0 for x in counters):
                    raise ValueError("unexpected public suite counters")
                result[field] = counters
    return result


def reconstruct(artifact, failed=None):
    task = fixtures.TASKS[artifact["task"]]
    files = {"solution.py": task["source"], "test.py": task["test"]}
    if digest(files) != artifact["initial_tree"]:
        raise ValueError("initial tree differs from the frozen fixture")
    edits = iter(artifact["edits"])
    for event in artifact["events"]:
        if event["op"] == "write" and event["outcome"] == "written":
            edit = next(edits)
            if edit["file"] not in files or edit["call"] != event["call"]:
                raise ValueError("edit and event disagree")
            files[edit["file"]] = edit["content"]
        if failed is not None and event["outcome"] == "failed":
            failed.append((event, files.copy()))
        if digest(files) != event["tree"]:
            raise ValueError("event tree differs from reconstructed file bytes")
    if next(edits, None) is not None or digest(files) != artifact["candidate_tree"]:
        raise ValueError("final tree differs from retained edits")
    return files


def export(source_dir, destination):
    metrics, artifacts = [], []
    for host in HOSTS:
        for task_id, task in sorted(fixtures.TASKS.items()):
            for arm in ARMS:
                key = f"{host}-{task_id}-{arm}"
                row = json.loads((source_dir / (key + ".json")).read_text())
                if (row["run_id"], row["host"], row["task"], row["condition"]) != (key, host, task_id, arm):
                    raise ValueError("row assignment does not match its filename")
                record = json.loads((source_dir / (key + ".artifact")).read_text())
                events = [public_event(e) for e in record["events"]]
                edits = [{k: e[k] for k in ("call", "file", "content")} for e in record["edits"]]
                for edit in edits:
                    # Exports are reviewed before committing. Fail closed on common local or secret markers.
                    if re.search(r"/(?:Users|Volumes|home|private|tmp)/|https?://|BEGIN .*PRIVATE KEY|"
                                 r"(?i:bearer\s+|(?:token|password|secret)\s*=)|[\w.+-]+@[\w.-]+\.[a-z]+",
                                 edit["content"]):
                        raise ValueError("candidate contains a potential private value; review offline")
                artifact = dict(run_id=key, task=task_id, initial_tree=digest(
                    {"solution.py": task["source"], "test.py": task["test"]}),
                    candidate_tree=row["candidate_tree"], events=events, edits=edits)
                if reconstruct(artifact) != record["files"] or len(edits) != row["writes"]:
                    raise ValueError("retained submission or write count differs from event replay")
                if not re.fullmatch(r"[a-f0-9]{40}", row["runner"]):
                    raise ValueError("unexpected runner identifier")
                metrics.append({k: row[k] for k in METRICS})
                artifacts.append(artifact)
    destination.mkdir(parents=True, exist_ok=True)
    save_rows(destination / "cells.jsonl", metrics)
    save_rows(destination / "artifacts.jsonl", artifacts)


def grade(job):
    # The scoring function receives only task id and candidate bytes. No host,
    # condition, publication score, terminal disposition or prior diagnostic enters it.
    task_id, files = job
    result = fixtures.evaluate(task_id, files["solution.py"], files["test.py"], executor.probe)
    if result.get("detail") == "InfrastructureError":
        return dict(score=None, checks=result["checks"], detail="InfrastructureError")
    return dict(score=result["passed"], checks=result["checks"], detail=result.get("detail"))


def controls(output):
    rows = []
    for task_id, task in sorted(fixtures.TASKS.items()):
        for kind, files in (
            ("seed", {"solution.py": task["source"], "test.py": task["test"]}),
            ("reference", {"solution.py": fixtures.REFERENCES[task_id], "test.py": fixtures.REFERENCE_TESTS[task_id]}),
        ):
            observation = grade((task_id, files))
            rows.append(dict(task=task_id, kind=kind, candidate_tree=digest(files), **observation))
    save_rows(output, rows)
    if not all(row["score"] is (row["kind"] == "reference") for row in rows):
        raise SystemExit("a grader control disagreed with its known result")
    print("six defective seed controls rejected; six reference solutions accepted")


def replay(data, output, workers):
    artifacts = read_rows(data / "artifacts.jsonl")
    rows = read_rows(data / "cells.jsonl")
    keyed = {a["run_id"]: a for a in artifacts}
    metrics = {row["run_id"]: row for row in rows}
    expected = {f"{host}-{task}-{arm}" for host in HOSTS for task in fixtures.TASKS for arm in ARMS}
    if set(keyed) != expected or set(metrics) != expected or len(artifacts) != 48 or len(rows) != 48:
        raise ValueError("missing, repeated or unexpected assigned cell")
    jobs, records, checkpoints = [], {}, {}
    order = sorted(expected)
    random.Random(12122026).shuffle(order)
    for key in order:
        a = keyed[key]
        failures = []
        files = reconstruct(a, failures)
        checkpoints[key] = []
        for event, version in failures:
            counts = []
            for tests in (version["test.py"], fixtures.TASKS[a["task"]]["test"]):
                try:
                    counts.append(json.loads(executor.probe(fixtures.PUBLIC, version["solution.py"], tests)))
                except (ValueError, TypeError):
                    counts.append(None)
            checkpoints[key].append(dict(tree=event["tree"], development_counts=counts[0],
                                         frozen_counts=counts[1],
                                         matches=counts == [event["development_counts"], event["frozen_counts"]]))
        if metrics[key]["candidate_tree"] != digest(files) or key.split("-")[1] != a["task"]:
            raise ValueError("submission digest or task assignment mismatch")
        if a["edits"] or any(e["outcome"] == "submitted" for e in a["events"]):
            jobs.append((key, (a["task"], files)))
        else:
            records[key] = dict(score=None, checks=0, detail="no_attributable_candidate")
    with ThreadPoolExecutor(max_workers=workers) as pool:
        for (key, _), result in zip(jobs, pool.map(grade, (job for _, job in jobs))):
            records[key] = result
    evidence = []
    for key in sorted(expected):
        score = records[key]
        row = metrics[key]
        matches = (score["score"] is row["independent_score"] and score["checks"] == row["oracle_checks"])
        matches = matches and all(event["matches"] for event in checkpoints[key])
        evidence.append(dict(run_id=key, candidate_tree=row["candidate_tree"], matches=matches,
                             prior_failed_checks=checkpoints[key], **score))
    save_rows(output, evidence)
    print(f"{len(evidence)} assignments; {len(jobs)} attributable candidates; "
          f"{sum(r['matches'] for r in evidence)} matched archived scores and check counts")
    print("replay scores", dict(Counter(str(r["score"]) for r in evidence)))
    if not all(r["matches"] for r in evidence):
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, default=DEFAULT_DATA)
    parser.add_argument("--export", type=Path, metavar="LOCAL_RUN_DIRECTORY")
    parser.add_argument("--controls", action="store_true")
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--workers", type=int, choices=range(1, 5), default=2)
    args = parser.parse_args()
    if args.controls:
        controls(args.out or args.data / "controls.jsonl")
    elif args.export:
        export(args.export, args.data)
    else:
        replay(args.data, args.out or args.data / "replay.jsonl", args.workers)
