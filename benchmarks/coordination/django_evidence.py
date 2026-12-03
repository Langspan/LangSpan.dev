"""Write publication rows from the frozen Django study without free-text agent or host output."""
import argparse
from datetime import datetime
import json
import math
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import django_experiment as experiment

COLUMNS = (
    "run_id started_at finished_at prereg_commit runner_commit stale_commit base_commit task_index task_id "
    "mechanism arm arm_order agent model dry_run agent_cli_version python_version "
    "langspan_binary_sha256 status first_pass_passed repair_needed repair_status repair_outcome "
    "correct_result tasks_total tasks_accepted interface_change final_interface_change "
    "silent_interference textual_conflict total_tokens cost_usd wall_clock_s turns "
    "auth_quota_error zero_turn_crash"
).split()
ATTEMPT_COLUMNS = (
    "attempt kind status outcome interface_change excluded_as integrated_tests tasks_accepted "
    "solo_a_pass solo_b_pass merged_pass textual_conflict silent_interference total_tokens "
    "cost_usd wall_clock_s turns max_budget_usd host_budget_exhausted"
).split()
TOKEN_KINDS = ("input", "cache_read", "cache_creation", "output")


def pick(values, keys):
    return {key: values.get(key) for key in keys}


def public_tokens(tokens):
    if tokens is None:
        return None
    if any(tokens.get(k) is not None and (type(tokens[k]) is not int or tokens[k] < 0)
           for k in TOKEN_KINDS):
        raise ValueError("unexpected token measurement")
    return pick(tokens, TOKEN_KINDS)


# All strings in these columns originate in the frozen harness. Reject new values
# until they have been reviewed, even when they look like harmless identifiers.
STATES = frozenset("""
    admitted auth_quota_error change_not_made failed host_crash initial interrupted
    made no_usd_allowance none not_applicable not_measured not_needed not_run partial
    passed ran refused repair reported sent setup_failed succeeded timed_out
    tool_check_failed unknown unknown_usage
""".split())
STATE_COLUMNS = {"status", "outcome", "kind", "integrated_tests", "interface_change",
                 "final_interface_change", "repair_status", "repair_outcome", "excluded_as",
                 "second_session_skipped"}
IDENTITIES = {
    "agent": {"claude-code", "standin"}, "task_id": set(experiment.FROZEN_TASK_IDS),
    "arm": set(experiment.ARMS), "mechanism": set(experiment.MECHANISMS),
    "model": {experiment.DEFAULT_MODEL}, "python_version": {experiment.EXPECTED_PYTHON_VERSION},
    "agent_cli_version": {f"{experiment.EXPECTED_CLAUDE_VERSION} (Claude Code)", "standin"},
}


def check_scalars(row):
    for name, value in row.items():
        if value is None:
            continue
        if name in STATE_COLUMNS:
            valid = isinstance(value, str) and value in STATES
        elif name in IDENTITIES:
            valid = isinstance(value, str) and value in IDENTITIES[name]
        elif name in {"started_at", "finished_at"}:
            valid = isinstance(value, str) and re.fullmatch(
                r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?\+00:00", value)
            if valid:
                datetime.fromisoformat(value)
        elif name == "run_id" or name.endswith("_commit") or name.endswith("_sha256"):
            size = 32 if name == "run_id" else 64 if name.endswith("_sha256") else 40
            valid = isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{size}}}", value)
        else:
            valid = type(value) in (bool, int, float) and math.isfinite(value)
        if not valid:
            raise ValueError(f"unreviewed public value in {name}")


def public_trial(source):
    trial = pick(source, COLUMNS)
    check_scalars(trial)
    trial["tokens"] = public_tokens(source.get("tokens"))
    trial["broadcast"] = None
    if source.get("broadcast"):
        bc = source["broadcast"]
        delivery = bc.get("delivered_to") or []
        if not all(type(n) is int and n in (1, 2) for n in delivery):
            raise ValueError("unexpected broadcast recipient")
        summary = pick(bc, ("status", "bytes"))
        check_scalars(summary)
        trial["broadcast"] = {**summary, "delivered_to": delivery}
    trial["langspan"] = None
    if source.get("langspan"):
        ls = source["langspan"]
        summary = pick(ls, ("notice_before_write", "writes_held", "saved_after_hold", "interface_notices"))
        ctx = pick(ls.get("context_added") or {}, ("status", "bytes", "turns"))
        check_scalars(summary)
        check_scalars(ctx)
        trial["langspan"] = {**summary, "context_added": ctx}
    attempts = []
    for a in source["attempts"]:
        out = {**pick(trial, ("run_id", "task_id", "arm")), **pick(a, ATTEMPT_COLUMNS)}
        check_scalars(out)
        out["tokens"] = public_tokens(a.get("tokens"))
        out["elapsed_s"] = a["wall_clock_s"]
        status = (a.get("tool_check") or {}).get("status")
        check_scalars({"status": status})
        out["tool_check"] = {"status": status}
        out["sessions"] = []
        for session in a.get("sessions", []):
            budget = pick(session, ("session", "status", "max_budget_usd", "host_budget_exhausted",
                                    "cost_usd", "total_tokens", "second_session_skipped"))
            check_scalars(budget)
            out["sessions"].append(budget)
        out["checks"] = {}
        for key in ("isolated_a_interface", "isolated_a_suite", "isolated_b_oracle",
                    "combined_interface", "combined_oracle", "combined_suite"):
            result = (a.get("checks") or {}).get(key)
            if isinstance(result, dict):
                evidence = pick(result, ("passed", "call_count", "tests", "exit", "helper_ok", "consumer_ok"))
                check_scalars(evidence)
                out["checks"][key] = evidence
        # A controlled category identifies the failed verification layer without exposing its log.
        out["reason"] = ",".join(k for k, v in out["checks"].items() if v["passed"] is False) or (
            out["outcome"] if out["outcome"] != "passed" else None)
        attempts.append(out)
    return trial, attempts


def provider_errors(transcript):
    """Retain only numeric HTTP errors from native result events."""
    if not transcript.is_file():
        return None
    errors = set()
    with transcript.open() as stream:
        for line in stream:
            event = json.loads(line)
            code = event.get("api_error_status")
            if (event.get("type") == "result" and event.get("is_error") is True
                    and type(code) is int and 400 <= code <= 599):
                errors.add(code)
    return sorted(errors)


def reconcile_attempt_files(trials_dir, originals):
    """Join all private records by run ID, including directories retained after recovery."""
    ledger = {row["run_id"]: row for row in originals}
    if not ledger or len(ledger) != len(originals):
        raise ValueError("empty ledger or duplicate trial run ID")
    directories = {}
    for directory in trials_dir.iterdir():
        if not directory.is_dir():
            continue
        record = json.loads((directory / "record.json").read_text())
        run_id = record["run_id"]
        if run_id in directories or ledger.get(run_id) != record:
            raise ValueError("trial record differs from the ledger or repeats a run ID")
        identity = pick(record, ("run_id", "task_id", "arm"))
        expected = [{**identity, **attempt} for attempt in record["attempts"]]
        actual = experiment.load_attempts_jsonl(directory / "attempts.jsonl")
        if not expected or actual != expected:
            raise ValueError("per-attempt file differs from the trial ledger")
        directories[run_id] = directory
    if directories.keys() != ledger.keys():
        raise ValueError("one or more ledger rows lack a retained trial directory")
    return directories


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    originals = experiment.load_attempts_jsonl(args.ledger)
    directories = reconcile_attempt_files(args.ledger.parent / "trials", originals)
    trials, attempts = [], []
    for source in originals:
        trial, rows = public_trial(source)
        if trial["agent"] == "claude-code":
            directory = directories[trial["run_id"]]
            for attempt in rows:
                if attempt["kind"] == "repair":
                    attempt["provider_http_errors"] = provider_errors(directory / "transcript-repair.jsonl")
                for session in attempt["sessions"]:
                    session["provider_http_errors"] = provider_errors(
                        directory / f"transcript-s{session['session']}.jsonl")
        trials.append(trial)
        attempts.extend(rows)
    # Publish only a projection that reproduces every frozen statistic and decision.
    original = experiment.summarize_attempts(originals)
    projected = experiment.summarize_attempts(trials)
    del original["generated_at"], projected["generated_at"]
    if projected != original:
        raise ValueError("projected trial rows changed the frozen summary")
    if args.destination.exists():
        parser.error("choose a new destination; existing evidence is preserved")
    args.destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.destination.parent) as staging:
        dataset = Path(staging) / "dataset"
        dataset.mkdir()
        for name, rows in (("trials", trials), ("attempts", attempts)):
            path = dataset / f"{name}.jsonl"
            path.write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in rows))
        dataset.rename(args.destination)


if __name__ == "__main__":
    main()
