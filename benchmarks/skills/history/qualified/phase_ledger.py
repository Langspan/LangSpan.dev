"""Export public phase metrics from the qualified Claude runner's retained event files."""
import argparse
import json
from pathlib import Path
import re


def nonnegative_int(value):
    return value if type(value) is int and value >= 0 else None


def model_name(value):
    if isinstance(value, str) and re.fullmatch(r"claude-(?:opus|sonnet|haiku)-(?:[0-9]+-)*[0-9]+", value):
        return value
    return None


def phase_metrics(events):
    """Project host-observed fields. Raw session IDs, results and commands stay private."""
    metrics = dict(observed_host=None, observed_host_version=None, configured_model=None,
                   observed_models=[], actual_turns=None, duration_api_ms=None, terminal_reason=None)
    if not events:
        return metrics
    init = events[0]
    if init.get("type") != "system" or init.get("subtype") != "init" or not init.get("session_id"):
        return metrics
    version = init.get("claude_code_version")
    if isinstance(version, str) and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        metrics.update(observed_host="claude-code", observed_host_version=version)
    metrics["configured_model"] = model_name(init.get("model"))
    session = init["session_id"]
    metrics["observed_models"] = sorted({
        name for event in events if event.get("type") == "assistant"
        and event.get("session_id") == session and not event.get("parent_tool_use_id")
        if (name := model_name((event.get("message") or {}).get("model")))
    })
    if any(event.get("session_id") != session for event in events):
        return metrics
    ends = [event for event in events if event.get("type") == "result"]
    if len(ends) != 1 or ends[0] is not events[-1] or ends[0].get("parent_tool_use_id"):
        return metrics
    end = ends[0]
    reason = end.get("terminal_reason")
    public_reasons = ("completed", "max_turns", "max_budget_usd", "max_budget",
                      "error", "interrupted", "canceled", "cancelled", "refused")
    metrics.update(actual_turns=nonnegative_int(end.get("num_turns")),
                   duration_api_ms=nonnegative_int(end.get("duration_api_ms")),
                   terminal_reason=reason if reason in public_reasons else None)
    return metrics


def closure_metrics(events, phase):
    """Report receipt and clean process completion separately, retaining monitored Bash activity."""
    root = events[0].get("session_id") if events else None
    stream = [e for e in events if root and e.get("session_id") == root and not e.get("parent_tool_use_id")]
    terminals = [e for e in stream if e.get("type") == "result"]
    end = terminals[0] if len(terminals) == 1 and stream[-1] is terminals[0] else {}
    starts = {e["task_id"]:e.get("is_backgrounded") for e in stream
              if e.get("subtype") == "task_started" and e.get("task_type") == "local_bash" and e.get("task_id")}
    finished = {e.get("task_id") for e in stream if e.get("subtype") == "task_notification"
                and e.get("status") in ("completed","failed","stopped","cancelled","killed")}
    return dict(native_success_receipt=end.get("subtype") == "success" and end.get("is_error") is False,
                completed_under_controller=phase.get("failure") is None,
                host_duration_ms=nonnegative_int(end.get("duration_ms")),
                local_bash_starts=len(starts),
                background_starts_without_terminal_notice=sum(
                    background is True and task not in finished for task,background in starts.items()))


def ledger(directory):
    for line in (directory / "results.jsonl").read_text().splitlines():
        row = json.loads(line)
        cell = row["run_id"]
        if not re.fullmatch(r"status-claude-(?:(?:baseline|skill|evidence|checkpoint)-[12]|(?:ordinary|caller)-3)", cell):
            raise ValueError("unrecognized qualified run ID")
        for i in range(len(row["phases"])):
            events = json.loads((directory / cell / f"events-{i}.json").read_text())
            yield dict(run_id=cell, phase_index=i, **phase_metrics(events), **closure_metrics(events,row["phases"][i]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("private_run_directory", type=Path)
    for phase in ledger(parser.parse_args().private_run_directory):
        print(json.dumps(phase, sort_keys=True, allow_nan=False))
