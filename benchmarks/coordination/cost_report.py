#!/usr/bin/env python3
"""Cost per accepted change and throughput per arm from run records (#973).

    python3 benchmarks/coordination/cost_report.py PATH... [--output FILE] [--json]

Reads coordination benchmark run records (schema versions 8, 9 and 10) under
one or more matrix or trial directories, plus optional ``costs.json`` sidecars
for operational cost lines not stored in ``record.json`` (installs, CI minutes,
human interventions, landing queue delay, tool calls and per-change overrides).

Reports per arm, per condition (when multiple workloads are present), per
matched pair (same family, session count and seed), per trial and per change:

- cost in each unit separately (tokens, wall time, installs, CI minutes,
  retries, abandoned work, human interventions and landing queue delay), each
  charged to the arm that incurred it, divided by changes that reached the
  target branch and passed the independent acceptance suite;
- accepted changes per million tokens and per elapsed hour, counting any repair
  round in both totals;
- paired first-pass and post-repair outcomes, keeping every failed, timed-out
  and abandoned change in the rows.

Missing measurements stay ``unknown`` (``null`` in JSON), never zero. For an
arm with zero accepted changes, total cost and a zero count are published and
each per-change quotient is ``undefined`` (``null`` in JSON).
"""

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import driver  # noqa: E402
import matrix  # noqa: E402
import runner  # noqa: E402

COSTS_SCHEMA_VERSION = 1
TOKEN_ORDER = ("input", "cache_read", "cache_creation", "output")
ARM_ORDER = ("worktrees", "langspan", "shared", "langspan_shared", "awareness_only", "langspan_remote")
COST_LINES = (
    "tokens",
    "wall_s",
    "installs",
    "ci_minutes",
    "retries",
    "abandoned_work",
    "human_interventions",
    "queue_delay_s",
)
COST_LINE_LABELS = {
    "tokens": "Tokens",
    "wall_s": "Wall (s)",
    "installs": "Installs",
    "ci_minutes": "CI (min)",
    "retries": "Retries",
    "abandoned_work": "Abandoned work",
    "human_interventions": "Human interventions",
    "queue_delay_s": "Queue delay (s)",
}
ABANDONED_TRIAL_STATUSES = ("interrupted", "setup_failed", "refused")
ABANDONED_PROCESS_STATUSES = ("timed_out", "interrupted", "abandoned", "killed", "canceled", "cancelled")

_NUMERIC_COST_KEYS = (
    "tokens", "wall_s", "installs", "ci_minutes", "retries", "abandoned_work",
    "human_interventions", "queue_delay_s", "tool_calls",
)
_TOP_COST_KEYS = set(_NUMERIC_COST_KEYS) | {"schema_version", "tasks", "repair"}
_TASK_COST_KEYS = set(_NUMERIC_COST_KEYS) | {
    "session", "reached_target", "post_repair_reached_target", "post_repair_accepted", "abandoned",
}
_REPAIR_COST_KEYS = set(_NUMERIC_COST_KEYS)


def _is_number(value):
    return type(value) in (int, float) and value >= 0


def _validate_cost_entry(entry, allowed, where):
    if not isinstance(entry, dict):
        raise ValueError("%s: expected object" % where)
    extra = set(entry) - allowed
    if extra:
        raise ValueError("%s: unexpected keys %s" % (where, sorted(extra)))
    for key in _NUMERIC_COST_KEYS:
        if key in entry and entry[key] is not None and not _is_number(entry[key]):
            raise ValueError("%s.%s: expected non-negative number or null" % (where, key))
    for key in ("reached_target", "post_repair_reached_target", "post_repair_accepted", "abandoned"):
        if key in entry and entry[key] is not None and not isinstance(entry[key], bool):
            raise ValueError("%s.%s: expected boolean or null" % (where, key))


def load_costs(path):
    """Read and validate an optional per-trial ``costs.json`` sidecar."""
    found, _ = runner.bounded_json(path, driver.MAX_CONFIG_BYTES)
    _validate_cost_entry(found, _TOP_COST_KEYS, str(path))
    version = found.get("schema_version")
    if version is not None and version != COSTS_SCHEMA_VERSION:
        raise ValueError("%s has schema_version %r; expected %d" % (path, version, COSTS_SCHEMA_VERSION))
    if "repair" in found and found["repair"] is not None:
        _validate_cost_entry(found["repair"], _REPAIR_COST_KEYS, "%s.repair" % path)
    if "tasks" in found and found["tasks"] is not None:
        if not isinstance(found["tasks"], list):
            raise ValueError("%s.tasks: expected array" % path)
        seen = set()
        for index, task in enumerate(found["tasks"]):
            _validate_cost_entry(task, _TASK_COST_KEYS, "%s.tasks[%d]" % (path, index))
            session = task.get("session")
            if type(session) is not int or session < 1:
                raise ValueError("%s.tasks[%d].session: expected positive integer" % (path, index))
            if session in seen:
                raise ValueError("%s.tasks: duplicate session %d" % (path, session))
            seen.add(session)
    return found


def load_repair_oracle(trial_dir, record):
    """Read the repair oracle JSON when referenced and safely contained in TRIAL_DIR."""
    repair = record.get("repair") or {}
    if repair.get("status") != "ran":
        return None
    rel = (repair.get("evidence") or {}).get("oracle")
    if not isinstance(rel, str) or not rel:
        return None
    base = trial_dir.resolve()
    target = (base / rel).resolve()
    try:
        target.relative_to(base)
    except ValueError:
        raise ValueError("%s: repair oracle path %r escapes the trial directory" % (trial_dir, rel))
    if not target.is_file():
        return None
    found, _ = runner.bounded_json(target, driver.MAX_CONFIG_BYTES)
    if not isinstance(found, dict) or not isinstance(found.get("tasks"), list):
        raise ValueError("%s: malformed repair oracle" % target)
    return found


def _load_trial_dir(directory):
    source = directory / "record.json"
    record, _ = runner.bounded_json(source, driver.MAX_CONFIG_BYTES)
    version = record.get("schema_version") if isinstance(record, dict) else None
    if version not in driver.READ_VERSIONS:
        raise ValueError("%s has schema version %s; the cost report reads version %s records"
                         % (source, version, " and ".join(map(str, driver.READ_VERSIONS))))
    costs_file = directory / "costs.json"
    costs = load_costs(costs_file) if costs_file.is_file() else None
    repair_oracle = load_repair_oracle(directory, record)
    return {"name": directory.name, "record": record, "costs": costs, "repair_oracle": repair_oracle}


def read_trials(paths):
    """Read trial records, optional ``costs.json`` sidecars and repair oracles
    from matrix or trial directories PATHS. Returns ``(loaded, missing)``."""
    loaded, missing = [], []
    for raw in paths:
        path = Path(raw)
        if not path.is_dir():
            raise ValueError("%s is not a directory" % path)
        if (path / "record.json").is_file():
            loaded.append(_load_trial_dir(path))
            continue
        directories = sorted(child for child in path.iterdir() if child.is_dir())
        missing += sorted(set(matrix.journaled(path / "matrix.jsonl")) - {d.name for d in directories})
        for directory in directories:
            if not (directory / "record.json").is_file():
                missing.append(directory.name)
                continue
            loaded.append(_load_trial_dir(directory))
    return loaded, missing


def _sum_tokens(token_dict):
    if not isinstance(token_dict, dict):
        return None
    values = [token_dict.get(name) for name in TOKEN_ORDER]
    if any(v is None for v in values):
        return None
    return sum(values)


def _sum_known(values):
    values = list(values)
    if not values or any(v is None for v in values):
        return None
    return sum(values)


def _arm_rank(arm):
    return (ARM_ORDER.index(arm) if arm in ARM_ORDER else len(ARM_ORDER), arm)


def _reached_first_pass(record, task, task_cost):
    if task_cost and task_cost.get("reached_target") is not None:
        return task_cost["reached_target"]
    if record.get("status") in ("refused", "setup_failed", "interrupted") and record.get("integrated_tests") == "unknown":
        return False
    if not task.get("merged"):
        return False
    pushes = task.get("pushes")
    if isinstance(pushes, dict):
        # In shared checkouts driver.py marks every session merged; a session
        # that never landed a push and neither completed nor was accepted did
        # not put its change on the target branch.
        if pushes.get("landed", 0) == 0 and task.get("completed") is not True and task.get("accepted") is not True:
            return False
    return True


def _post_repair_verdict(record, task, task_cost, repair_oracle_by_session, first_reached, first_accepted):
    repair = record.get("repair") or {}
    status = repair.get("status")
    override_reached = task_cost.get("post_repair_reached_target") if task_cost else None
    override_accepted = task_cost.get("post_repair_accepted") if task_cost else None
    if status != "ran":
        reached = override_reached if override_reached is not None else first_reached
        accepted = override_accepted if override_accepted is not None else first_accepted
        return reached, (False if reached is False else accepted)
    if driver.repair_check_failed(repair):
        return (override_reached if override_reached is not None else first_reached, None)
    if override_reached is not None and override_accepted is not None:
        return override_reached, (False if override_reached is False else override_accepted)
    verdict = repair_oracle_by_session.get(task["session"])
    if verdict is not None:
        reached = override_reached if override_reached is not None else bool(verdict.get("merged", True))
        raw_accepted = verdict.get("accepted") if override_accepted is None else override_accepted
        return reached, (False if not reached else raw_accepted)
    # Without a per-task repair oracle file on disk, only unanimous outcomes
    # determine every individual task's post-repair acceptance.
    reached = override_reached if override_reached is not None else True
    tasks_total = record.get("tasks_total")
    repair_accepted = repair.get("tasks_accepted")
    if override_accepted is not None:
        accepted = override_accepted
    elif repair.get("succeeded") is True and repair_accepted == tasks_total:
        accepted = True
    elif repair_accepted == 0:
        accepted = False
    else:
        accepted = None
    return reached, (False if not reached else accepted)


def _is_abandoned(record, task, task_cost, first_reached, final_accepted):
    if final_accepted is True:
        return False
    if task_cost and task_cost.get("abandoned") is not None:
        return task_cost["abandoned"]
    if record.get("status") in ABANDONED_TRIAL_STATUSES:
        return True
    if record.get("status") == "timed_out" and task.get("process_status") is None:
        return True
    if task.get("process_status") in ABANDONED_PROCESS_STATUSES:
        return True
    if task.get("stopped") is True and not first_reached:
        return True
    pushes = task.get("pushes")
    if isinstance(pushes, dict) and pushes.get("landed", 0) == 0 and not first_reached:
        return True
    return False


def _classify_change(first_accepted, final_accepted, abandoned):
    if final_accepted is True:
        return "accepted" if first_accepted is True else "repaired"
    if abandoned:
        return "abandoned"
    if final_accepted is False:
        return "failed"
    return "unknown"


def _task_cost_value(key, task, task_cost, outcome):
    if task_cost and key in task_cost and task_cost[key] is not None:
        return task_cost[key]
    if key == "tokens":
        return _sum_tokens(task.get("tokens"))
    if key == "wall_s":
        ms = task.get("duration_ms")
        return None if ms is None else round(ms / 1000.0, 3)
    if key == "retries":
        pushes = task.get("pushes")
        if isinstance(pushes, dict) and "retries" in pushes:
            return pushes["retries"]
        return None
    if key == "abandoned_work":
        return None if outcome == "unknown" else (1 if outcome == "abandoned" else 0)
    return None


def _trial_tokens(record, costs):
    if costs and costs.get("tokens") is not None:
        return costs["tokens"]
    run_section = (record.get("cost") or {}).get("run") or {}
    run_tokens = _sum_tokens(run_section.get("tokens"))
    if run_tokens is None:
        run_tokens = _sum_tokens((record.get("tokens") or {}).get("total"))
    repair = record.get("repair") or {}
    extra_repair = (costs.get("repair") or {}).get("tokens") if costs else None
    if repair.get("status") == "ran":
        repair_tokens = extra_repair if extra_repair is not None else _sum_tokens(repair.get("tokens"))
    else:
        repair_tokens = 0
    if run_tokens is None or repair_tokens is None:
        return None
    return run_tokens + repair_tokens


def _trial_wall_s(record, costs):
    if costs and costs.get("wall_s") is not None:
        return float(costs["wall_s"])
    run_wall = record.get("elapsed_s")
    repair = record.get("repair") or {}
    if run_wall is not None:
        if repair.get("status") == "ran":
            repair_wall = repair.get("elapsed_s")
            if repair_wall is None:
                return None
            return round(run_wall + repair_wall, 3)
        return round(run_wall, 3)
    if record.get("status") in ("refused", "setup_failed", "interrupted") and record.get("total_elapsed_s") is not None:
        return round(record["total_elapsed_s"], 3)
    return None


def _trial_cost_line(key, record, costs, changes):
    if key == "tokens":
        return _trial_tokens(record, costs)
    if key == "wall_s":
        return _trial_wall_s(record, costs)
    if costs and key in costs and costs[key] is not None:
        return costs[key]
    task_values = [change[key] for change in changes]
    repair_costs = (costs or {}).get("repair") or {}
    repair_ran = (record.get("repair") or {}).get("status") == "ran"
    if task_values and all(v is not None for v in task_values):
        repair_extra = repair_costs.get(key)
        if repair_ran:
            if repair_extra is not None:
                return sum(task_values) + repair_extra
            if key == "abandoned_work":
                return sum(task_values)
        elif key == "abandoned_work" or (costs and costs.get("tasks") is not None):
            return sum(task_values) + (repair_extra or 0)
    if key == "retries":
        pushes = record.get("pushes") or {}
        if pushes.get("status") == "reported" and pushes.get("retries") is not None:
            return pushes["retries"] + (repair_costs.get("retries") or 0)
        return None
    if key == "abandoned_work":
        if changes and all(change["outcome"] != "unknown" for change in changes):
            return sum(change["outcome"] == "abandoned" for change in changes) + (repair_costs.get("abandoned_work") or 0)
        return None
    return None


def extract_trial(name, record, costs=None, repair_oracle=None):
    """Extract one trial row and its per-change rows from RECORD and optional
    COSTS sidecar and REPAIR_ORACLE."""
    task_costs = {item["session"]: item for item in (costs or {}).get("tasks") or ()}
    repair_by_session = {item["session"]: item for item in (repair_oracle or {}).get("tasks") or ()
                         if isinstance(item, dict) and "session" in item}
    changes = []
    for task in record.get("tasks") or ():
        tc = task_costs.get(task["session"])
        first_reached = _reached_first_pass(record, task, tc)
        raw_first = task.get("accepted")
        first_accepted = False if not first_reached else raw_first
        post_reached, post_accepted = _post_repair_verdict(
            record, task, tc, repair_by_session, first_reached, first_accepted)
        abandoned = _is_abandoned(record, task, tc, first_reached, post_accepted)
        outcome = _classify_change(first_accepted, post_accepted, abandoned)
        row = {
            "trial": name,
            "agent": record["agent"],
            "arm": record["arm"],
            "family": record["family"],
            "sessions": record["sessions"],
            "seed": record["seed"],
            "stagger_s": record.get("stagger_s", 0),
            "session": task["session"],
            "task_id": task["task_id"],
            "role": task["role"],
            "outcome": outcome,
            "reached_first_pass": first_reached,
            "accepted_first_pass": first_accepted,
            "reached_post_repair": post_reached,
            "accepted_post_repair": post_accepted,
            "tool_calls": tc.get("tool_calls") if tc else None,
            "turns": task.get("turns"),
        }
        for key in COST_LINES:
            row[key] = _task_cost_value(key, task, tc, outcome)
        row["missing"] = [key for key in (*COST_LINES, "tool_calls") if row[key] is None]
        changes.append(row)

    repair = record.get("repair") or {}
    first_pass_known = bool(changes) and all(c["accepted_first_pass"] is not None for c in changes)
    first_pass_accepted = (sum(c["accepted_first_pass"] is True for c in changes)
                           if first_pass_known else record.get("tasks_accepted"))
    final_known = bool(changes) and all(c["accepted_post_repair"] is not None for c in changes)
    if final_known:
        final_accepted = sum(c["accepted_post_repair"] is True for c in changes)
    elif repair.get("status") == "ran" and not driver.repair_check_failed(repair):
        final_accepted = repair.get("tasks_accepted")
    else:
        final_accepted = (record.get("cost") or {}).get("tasks_accepted")

    repaired_count = (sum(c["outcome"] == "repaired" for c in changes)
                      if final_known and first_pass_known
                      else (max(0, final_accepted - first_pass_accepted)
                            if final_accepted is not None and first_pass_accepted is not None
                            and repair.get("status") == "ran" else None))
    failed_count = sum(c["outcome"] == "failed" for c in changes) if changes else 0
    abandoned_count = sum(c["outcome"] == "abandoned" for c in changes) if changes else 0

    trial = {
        "trial": name,
        "agent": record["agent"],
        "dry_run": bool(record.get("dry_run")),
        "arm": record["arm"],
        "family": record["family"],
        "sessions": record["sessions"],
        "seed": record["seed"],
        "stagger_s": record.get("stagger_s", 0),
        "status": record["status"],
        "tasks_total": record["tasks_total"],
        "first_pass_verdict": record.get("integrated_tests", "unknown"),
        "first_pass_accepted": first_pass_accepted,
        "first_pass_wall_s": None if record.get("elapsed_s") is None else round(record["elapsed_s"], 3),
        "repair_status": repair.get("status", "not_run"),
        "post_repair_verdict": (repair.get("integrated_tests", "unknown") if repair.get("status") == "ran"
                                else record.get("integrated_tests", "unknown")),
        "final_accepted": final_accepted,
        "repaired_changes": repaired_count,
        "failed_changes": failed_count,
        "abandoned_changes": abandoned_count,
        "versions": record.get("versions") or {},
    }
    for key in COST_LINES:
        trial[key] = _trial_cost_line(key, record, costs, changes)
    trial["missing"] = [key for key in COST_LINES if trial[key] is None]
    return trial, changes


def _quotient(total, accepted):
    """Per-accepted-change quotient: None when total or accepted is unknown or
    accepted is zero (undefined)."""
    if total is None or accepted is None or accepted == 0:
        return None
    return total / accepted


def _throughput(accepted, budget, scale):
    if accepted is None or budget is None or budget == 0:
        return None
    return accepted * scale / budget


def _summarize_group(key_fields, key_values, trial_rows, change_rows):
    first_accepted = _sum_known(t["first_pass_accepted"] for t in trial_rows)
    final_accepted = _sum_known(t["final_accepted"] for t in trial_rows)
    repaired = _sum_known(t["repaired_changes"] for t in trial_rows)
    totals = {line: _sum_known(t[line] for t in trial_rows) for line in COST_LINES}
    per_accepted = {line: _quotient(totals[line], final_accepted) for line in COST_LINES}
    row = dict(zip(key_fields, key_values))
    row.update(
        trials=len(trial_rows),
        changes_total=sum(t["tasks_total"] for t in trial_rows),
        first_pass_passed_trials=sum(t["first_pass_verdict"] == "passed" for t in trial_rows),
        post_repair_passed_trials=sum(t["post_repair_verdict"] == "passed" for t in trial_rows),
        repairs_ran=sum(t["repair_status"] == "ran" for t in trial_rows),
        first_pass_accepted=first_accepted,
        repaired_changes=repaired,
        accepted_changes=final_accepted,
        failed_changes=sum(c["outcome"] == "failed" for c in change_rows),
        abandoned_changes=sum(c["outcome"] == "abandoned" for c in change_rows),
        unknown_changes=sum(c["outcome"] == "unknown" for c in change_rows),
        totals=totals,
        per_accepted_change=per_accepted,
        accepted_per_million_tokens=_throughput(final_accepted, totals["tokens"], 1_000_000.0),
        accepted_per_hour=_throughput(final_accepted, totals["wall_s"], 3600.0),
        missing=[line for line in COST_LINES if totals[line] is None],
    )
    return row


def summarize_groups(trial_rows, change_rows, key_fields):
    grouped_trials, grouped_changes = {}, {}
    for trial in trial_rows:
        key = tuple(trial[field] for field in key_fields)
        grouped_trials.setdefault(key, []).append(trial)
    for change in change_rows:
        key = tuple(change[field] for field in key_fields)
        grouped_changes.setdefault(key, []).append(change)

    def sort_key(key):
        parts = list(key)
        if "arm" in key_fields:
            idx = key_fields.index("arm")
            parts[idx] = _arm_rank(parts[idx])
        return tuple(parts)

    return [_summarize_group(key_fields, key, grouped_trials[key], grouped_changes.get(key, []))
            for key in sorted(grouped_trials, key=sort_key)]


def pair_trials(trial_rows):
    """Group matched trials by (agent, family, sessions, stagger_s, seed) across arms."""
    arms_by_cell = {}
    for trial in trial_rows:
        cell_key = (trial["agent"], trial["family"], trial["sessions"], trial["stagger_s"])
        arms_by_cell.setdefault(cell_key, set()).add(trial["arm"])
    pairs = {}
    for trial in trial_rows:
        pair_key = (trial["agent"], trial["family"], trial["sessions"], trial["stagger_s"], trial["seed"])
        pairs.setdefault(pair_key, []).append(trial)
    found = []
    for pair_key in sorted(pairs):
        agent, family, sessions, stagger_s, seed = pair_key
        entries = sorted(pairs[pair_key], key=lambda t: (_arm_rank(t["arm"]), t["trial"]))
        expected_arms = sorted(arms_by_cell[(agent, family, sessions, stagger_s)], key=_arm_rank)
        present = {t["arm"] for t in entries}
        found.append({
            "agent": agent,
            "family": family,
            "sessions": sessions,
            "stagger_s": stagger_s,
            "seed": seed,
            "missing_arms": [arm for arm in expected_arms if arm not in present],
            "arms": {
                t["arm"]: {
                    "trial": t["trial"],
                    "status": t["status"],
                    "tasks_total": t["tasks_total"],
                    "first_pass_verdict": t["first_pass_verdict"],
                    "first_pass_accepted": t["first_pass_accepted"],
                    "first_pass_wall_s": t["first_pass_wall_s"],
                    "repair_status": t["repair_status"],
                    "post_repair_verdict": t["post_repair_verdict"],
                    "final_accepted": t["final_accepted"],
                    "wall_s": t["wall_s"],
                    "tokens": t["tokens"],
                    "human_interventions": t["human_interventions"],
                }
                for t in entries
            },
        })
    return found


def analyze(loaded, missing=()):
    """Build the full structured cost-per-accepted-change analysis from LOADED
    trial dicts and MISSING trial names."""
    trial_rows, change_rows = [], []
    for item in loaded:
        trial, changes = extract_trial(item["name"], item["record"], item.get("costs"), item.get("repair_oracle"))
        trial_rows.append(trial)
        change_rows.extend(changes)
    trial_rows.sort(key=lambda t: (t["agent"], t["family"], t["sessions"], t["stagger_s"], t["seed"],
                                   _arm_rank(t["arm"]), t["trial"]))
    change_rows.sort(key=lambda c: (c["agent"], c["family"], c["sessions"], c["stagger_s"], c["seed"],
                                    _arm_rank(c["arm"]), c["trial"], c["session"]))
    arm_summary = summarize_groups(trial_rows, change_rows, ("agent", "stagger_s", "arm"))
    conditions = summarize_groups(trial_rows, change_rows, ("agent", "family", "sessions", "stagger_s", "arm"))
    paired = pair_trials(trial_rows)
    versions = {}
    for key in ("agent_cli", "requested_model", "models", "langspan_commit", "langspan_binary_sha256", "git", "python"):
        values = set()
        for trial in trial_rows:
            value = trial["versions"].get(key)
            values.update(value if isinstance(value, list) else [value])
        versions[key] = sorted(str(v) if v is not None else "unknown" for v in values)
    return {
        "dry_run_trials": sum(t["dry_run"] for t in trial_rows),
        "trials_count": len(trial_rows),
        "changes_count": len(change_rows),
        "arms": arm_summary,
        "conditions": conditions,
        "paired": paired,
        "trials": [{k: v for k, v in t.items() if k != "versions"} for t in trial_rows],
        "changes": change_rows,
        "missing_records": sorted(missing),
        "versions": versions,
        "seeds": sorted({t["seed"] for t in trial_rows}),
    }


# --- Markdown rendering ------------------------------------------------------

def _fmt_number(value, line=None):
    if value is None:
        return "unknown"
    if line == "tokens":
        return format(round(value), ",")
    if isinstance(value, int) and not isinstance(value, bool):
        return format(value, ",")
    if isinstance(value, float):
        return "%g" % round(value, 2)
    return str(value).replace("|", "\\|")


def _fmt_bool(value):
    if value is None:
        return "unknown"
    return "yes" if value else "no"


def _fmt_fraction(part, total):
    return "unknown" if part is None else "%d of %d" % (part, total)


def _fmt_quotient(total, accepted, line):
    if total is None or accepted is None:
        return "unknown"
    if accepted == 0:
        return "undefined"
    return _fmt_number(total / accepted, line)


def _fmt_throughput(value, accepted, budget):
    if accepted is None or budget is None:
        return "unknown"
    if budget == 0:
        return "undefined"
    return "%.2f" % value


def _table(header, rows):
    lines = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    return lines + ["| " + " | ".join(str(cell).replace("|", "\\|") for cell in row) + " |" for row in rows]


def _arm_table_rows(groups, include_condition):
    rows = []
    for g in groups:
        accepted = g["accepted_changes"]
        prefix = ([g["agent"], g["family"], g["sessions"], g["stagger_s"], g["arm"]]
                  if include_condition else [g["agent"], g["stagger_s"], g["arm"]])
        row = prefix + [
            g["trials"],
            _fmt_fraction(g["first_pass_accepted"], g["changes_total"]),
            "unknown" if g["repaired_changes"] is None else g["repaired_changes"],
            _fmt_fraction(accepted, g["changes_total"]),
            g["failed_changes"],
            g["abandoned_changes"],
        ]
        for line in COST_LINES:
            row.append(_fmt_number(g["totals"][line], line))
            row.append(_fmt_quotient(g["totals"][line], accepted, line))
        row.append(_fmt_throughput(g["accepted_per_million_tokens"], accepted, g["totals"]["tokens"]))
        row.append(_fmt_throughput(g["accepted_per_hour"], accepted, g["totals"]["wall_s"]))
        row.append(", ".join(g["missing"]) or "none")
        rows.append(row)
    return rows


def _arm_table_header(include_condition):
    prefix = (["Agent", "Family", "N", "Stagger (s)", "Arm"]
              if include_condition else ["Agent", "Stagger (s)", "Arm"])
    header = prefix + [
        "Trials", "First-pass accepted", "Repaired", "Final accepted", "Failed", "Abandoned",
    ]
    for line in COST_LINES:
        label = COST_LINE_LABELS[line]
        header += [label + " total", label + " / accepted"]
    header += ["Accepted / 1M tokens", "Accepted / hour", "Missing"]
    return header


def render_markdown(analysis):
    """Render the Markdown cost-per-accepted-change report from ANALYSIS."""
    dry = analysis["dry_run_trials"]
    total_trials = analysis["trials_count"]
    lines = ["# Cost per accepted change", ""]
    lines.append(
        "Dry run: %d of %d trials used the stand-in agent, which makes no model call; those rows measure "
        "the harness, not agents." % (dry, total_trials)
        if dry else
        "Every trial ran real agent sessions; the agents and models are listed under Versions and seeds."
    )
    lines += [
        "",
        "Every trial and every change stays in the tables, including failed, timed-out and abandoned work. "
        "Each cost unit is reported separately and charged to the arm that incurred it. "
        "When an arm has zero accepted changes, total cost and a zero count are shown and per-change quotients are `undefined`. "
        "Unmeasured values are `unknown`, never zero.",
        "",
        "## Per arm",
        "",
    ]
    lines += _table(_arm_table_header(include_condition=False),
                    _arm_table_rows(analysis["arms"], include_condition=False))

    cells = {(c["family"], c["sessions"]) for c in analysis["conditions"]}
    if len(cells) > 1:
        lines += ["", "## Per arm by condition", ""]
        lines += _table(_arm_table_header(include_condition=True),
                        _arm_table_rows(analysis["conditions"], include_condition=True))

    lines += ["", "## Paired first-pass and post-repair outcomes", ""]
    paired_rows = []
    for pair in analysis["paired"]:
        label = "%s / N=%d / seed %d" % (pair["family"], pair["sessions"], pair["seed"])
        missing_note = (", ".join(pair["missing_arms"]) if pair["missing_arms"] else "none")
        for arm in sorted(pair["arms"], key=_arm_rank):
            entry = pair["arms"][arm]
            paired_rows.append([
                label,
                pair["agent"],
                arm,
                entry["status"],
                _fmt_fraction(entry["first_pass_accepted"], entry["tasks_total"]),
                entry["first_pass_verdict"],
                _fmt_number(entry["first_pass_wall_s"], "wall_s"),
                entry["repair_status"],
                _fmt_fraction(entry["final_accepted"], entry["tasks_total"]),
                entry["post_repair_verdict"],
                _fmt_number(entry["wall_s"], "wall_s"),
                _fmt_number(entry["tokens"], "tokens"),
                _fmt_number(entry["human_interventions"], "human_interventions"),
                missing_note,
            ])
    lines += _table([
        "Pair", "Agent", "Arm", "Status", "First-pass accepted", "First-pass verdict",
        "First-pass wall (s)", "Repair", "Post-repair accepted", "Post-repair verdict",
        "Total wall (s)", "Total tokens", "Human interventions", "Missing arms in pair",
    ], paired_rows)

    lines += ["", "## Trials", ""]
    trial_table_rows = []
    for t in analysis["trials"]:
        row = [
            t["trial"], t["arm"], t["family"], t["sessions"], t["seed"], t["status"],
            _fmt_fraction(t["first_pass_accepted"], t["tasks_total"]),
            t["repair_status"],
            _fmt_fraction(t["final_accepted"], t["tasks_total"]),
            t["failed_changes"], t["abandoned_changes"],
        ]
        row += [_fmt_number(t[line], line) for line in COST_LINES]
        row.append(", ".join(t["missing"]) or "none")
        trial_table_rows.append(row)
    lines += _table(
        ["Trial", "Arm", "Family", "N", "Seed", "Status", "First-pass accepted", "Repair",
         "Final accepted", "Failed", "Abandoned"]
        + [COST_LINE_LABELS[line] for line in COST_LINES]
        + ["Missing"],
        trial_table_rows,
    )

    lines += ["", "## Changes", ""]
    change_table_rows = []
    for c in analysis["changes"]:
        row = [
            c["trial"], c["arm"], c["session"], c["task_id"], c["role"], c["outcome"],
            _fmt_bool(c["reached_first_pass"]), _fmt_bool(c["accepted_first_pass"]),
            _fmt_bool(c["reached_post_repair"]), _fmt_bool(c["accepted_post_repair"]),
        ]
        row += [_fmt_number(c[line], line) for line in COST_LINES]
        row += [_fmt_number(c["tool_calls"]), _fmt_number(c["turns"]), ", ".join(c["missing"]) or "none"]
        change_table_rows.append(row)
    lines += _table(
        ["Trial", "Arm", "Session", "Task", "Role", "Outcome",
         "Reached (first pass)", "Accepted (first pass)", "Reached (post-repair)", "Accepted (post-repair)"]
        + [COST_LINE_LABELS[line] for line in COST_LINES]
        + ["Tool calls", "Turns", "Missing"],
        change_table_rows,
    )

    if analysis["missing_records"]:
        lines += ["", "No record (trial directory or journal entry without `record.json`): "
                  + ", ".join(analysis["missing_records"]) + "."]

    lines += [
        "",
        "No result here is a LangSpan advantage unless the recorded counts show it. "
        "Read lower cost alongside accepted changes and human interventions.",
        "",
        "## Versions and seeds",
        "",
    ]
    for label, key in (
        ("Agent CLI", "agent_cli"), ("Requested model", "requested_model"), ("Models", "models"),
        ("LangSpan commit", "langspan_commit"), ("LangSpan binary SHA-256", "langspan_binary_sha256"),
        ("Git", "git"), ("Python", "python"),
    ):
        lines.append("- %s: %s" % (label, ", ".join(analysis["versions"][key]) or "none"))
    lines.append("- Seeds: " + ", ".join(str(seed) for seed in analysis["seeds"]))
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("paths", nargs="+", type=Path, help="matrix or trial directories")
    parser.add_argument("--output", type=Path, help="file to write; prints to stdout when omitted")
    parser.add_argument("--json", action="store_true", dest="as_json", help="emit structured JSON instead of Markdown")
    args = parser.parse_args(argv)
    try:
        loaded, missing = read_trials(args.paths)
        if not loaded:
            raise ValueError("no trial record under " + ", ".join(map(str, args.paths)))
        analysis = analyze(loaded, missing)
        body = (json.dumps(analysis, indent=2) + "\n") if args.as_json else render_markdown(analysis)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(json.dumps({"error": "%s: %s" % (type(error).__name__, error)}), file=sys.stderr)
        return 2
    if args.output is not None:
        args.output.write_text(body, encoding="utf-8")
        print(json.dumps({
            "report": str(args.output),
            "format": "json" if args.as_json else "markdown",
            "trials": analysis["trials_count"],
            "changes": analysis["changes_count"],
            "without_record": len(analysis["missing_records"]),
        }))
    else:
        sys.stdout.write(body)
    return 0


if __name__ == "__main__":
    sys.exit(main())
