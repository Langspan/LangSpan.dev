import json
from pathlib import Path

CANDIDATE = json.loads((Path(__file__).resolve().parents[3] / "docs/evidence/crew-1325/candidate.json").read_text())
RESET = ("participant_files", "processes", "host_history", "service_state")
PHASES = ("first", "repair", "evaluation", "rescue")
ROLES = {"lead", "worker1", "worker2", "worker3"}


def expected_conditions(harness, arm):
    return dict(CANDIDATE, harness=harness, skill_hashes=CANDIDATE["skill_hashes"][arm])


def record(path):
    try:
        value = json.loads(path.read_text())
    except (OSError, ValueError):
        return {}
    return value if isinstance(value, dict) else {}


def mapping(record, name):
    value = record.get(name)
    return value if isinstance(value, dict) else {}


def slot_problems(directory, row, harness):
    setup = record(directory / "setup.json")
    isolation = mapping(setup, "isolation")
    for key in RESET:
        if isolation.get(key) is not True:
            yield f"isolation: {key}"
    conditions = mapping(setup, "conditions")
    for key, expected in expected_conditions(harness, row["arm"]).items():
        if conditions.get(key) != expected:
            yield f"changed or missing {key}"

    provider = record(directory / "provider.json")
    if (type(provider.get("slot")) is not int or provider["slot"] != row["slot"]
            or not isinstance(provider.get("receipt"), str) or not provider["receipt"].strip()):
        yield "missing slot usage receipt"
    members = mapping(provider, "members")
    first = row.get("first_threads", [])
    if (set(members) != ROLES or not all(isinstance(v, str) and v for v in members.values())
            or len(set(first)) != 4 or set(members.values()) != set(first)):
        yield "incomplete four-member usage receipts"
    if any(thread != members.get("lead") for thread in row.get("repair_threads", [])):
        yield "repair usage outside the original lead"
    amounts = mapping(provider, "threads")
    if amounts.keys() != row["threads"].keys():
        yield "usage receipt thread roster mismatch"
    for identity, meter in row["threads"].items():
        amount = amounts.get(identity)
        if (meter.get("complete") is not True or type(amount) is not int
                or amount != meter["input"] + meter["output"]):
            yield f"incomplete or mismatched usage for {identity}"
    charges = mapping(provider, "phases")
    for phase in PHASES:
        if type(charges.get(phase)) is not int or charges[phase] != row[phase]:
            yield f"unreconciled {phase} charges"
    if row["reconciliation"] or sum(row[p] for p in PHASES) != row["tokens"]:
        yield "unallocated provider charges"
