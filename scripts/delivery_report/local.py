import json
import re
import sqlite3
from contextlib import closing


def read_attempts(state, workspace, onto, since, cutoff, logs=None):
    turns, active, checks, receipts, aliases = {}, {}, {}, {}, {}
    database = (state / "state.sqlite3").resolve().as_uri() + "?mode=ro"
    query = """SELECT recorded_at_ms, event_json FROM events WHERE recorded_at_ms <= ?
               AND json_extract(event_json, '$.type') IN
               ('booted','turn_queue_joined','turn_queue_left','turn_taken','turn_expired',
                'turn_released','check_recorded','landed') ORDER BY seq"""
    with closing(sqlite3.connect(database, uri=True)) as db:
        for at, raw in db.execute(query, (cutoff,)):
            event = json.loads(raw)
            kind = event["type"]
            if kind == "booted":
                for turn in turns.values():
                    if "end" not in turn:
                        turn.update(end=at, result="coordinator restarted")
                continue
            row = next((event[k] for k in ("waiter", "turn", "check", "landing") if k in event), event)
            if row.get("workspace_id") != workspace or row.get("onto", onto) != onto:
                continue
            if kind == "check_recorded":
                if row["name"] == "land-gate":
                    checks[row["check_id"]] = dict(row, at=at)
                continue
            if kind == "landed":
                receipts[row["landing_id"]] = dict(row, at=at)
                aliases.update({r["to"]: r["from"] for r in row.get("rebased", [])})
                continue
            ticket = row.get("ticket", row.get("turn_id"))
            turn = turns.setdefault(ticket, dict(id=ticket, first=at, attempts=[], result="waiting"))
            if kind == "turn_queue_joined":
                turn["queued"] = at
            elif kind == "turn_taken":
                turn.pop("end", None)
                turn.update(taken=at, result="running")
            else:
                turn.update(end=at, result=row.get("reason", kind), attempts=row.get("attempts", []))
    for turn in turns.values():
        if turn.get("end", cutoff) < since or "merge-back" in turn["id"]:
            continue
        for index, attempt in enumerate(turn["attempts"] or [{}], 1):
            head = attempt.get("commit_oid")
            result = attempt.get("result", {}).get("type", turn["result"])
            row = dict(id=f"{turn['id']}/{index}", target=attempt.get("target_oid"), head=head,
                       result=result, queued=turn.get("queued"), taken=turn.get("taken"),
                       end=turn.get("end"))
            matches = [c for c in checks.values() if head and c["head_oid"] == head and
                       turn["first"] <= c["at"] <= turn.get("end", cutoff)]
            if len(matches) == 1:
                row["check"] = matches[0]
            active[row["id"]] = row
    for receipt in receipts.values():
        if receipt["at"] < since:
            continue
        matches = [r for r in active.values() if r.get("taken") is not None and
                   r["taken"] <= receipt["at"] <= (r.get("end") or cutoff) and
                   ((r["result"] == "landed" and r["head"] == receipt["commit_oid"]) or
                    (r["result"] == "running" and not r["head"]))]
        row = matches[0] if len(matches) == 1 else dict(
            id=receipt["landing_id"], result="landed", head=receipt["commit_oid"], target=None)
        row.update(push=receipt["at"], receipt=receipt["landing_id"], head=receipt["commit_oid"], result="landed")
        check = checks.get(receipt["check_id"])
        if check and check["tree_oid"] == receipt["tree_oid"]:
            row["check"] = check
        active[row["id"]] = row
    for row in active.values():
        check = row.get("check", {})
        if check and row.get("taken") is not None and check["at"] < row["taken"]:
            row["reused_check"] = check["check_id"]
            continue
        row["gate_result"] = check.get("at")
        row["gate_execution_ms"] = check.get("duration_ms")
        identifier = check.get("check_id", "")
        match = re.fullmatch(r"gate-(\d+)-\d+-\d+-([a-f0-9]+)", identifier)
        archive = state / f"land-gate-{workspace}.runs" / identifier / f"land-gate-{workspace}.log"
        if match and match[2] == check["tree_oid"] and archive.is_file():
            row.update(gate_start=int(match[1]), gate_log=str(archive))
    if logs:
        for path in sorted(logs.glob("gate-*.log")):
            with path.open("rb") as stream:
                match = re.search(rb"Testing core ([a-f0-9]{40,64}) with", stream.read(4096))
            if match:
                for row in active.values():
                    if row["head"] == match[1].decode():
                        row.setdefault("log_copies", []).append(path.name)
    for replay, original in aliases.items():
        seen = {replay}
        while original in aliases and original != aliases[original]:
            if original in seen:
                raise ValueError(f"cyclic landing rewrite for {replay}")
            seen.add(original)
            original = aliases[original]
        aliases[replay] = original
    return list(active.values()), aliases


def follower(directory, cutoff):
    runs = {}
    for path in [*sorted((directory / "runs").glob("*.json")), directory / "state.json"]:
        if not path.is_file():
            continue
        record = json.loads(path.read_text())
        key = str(record.get("run_id", "legacy"))
        decisions = record.get("decisions") or [record]
        visible = [d for d in decisions if d.get("at_ms") is not None and d["at_ms"] <= cutoff]
        if visible:
            runs[key] = dict(id=key, decisions=visible)
    return list(runs.values())


def follower_log(paths, pr, head):
    observations = []
    for path in dict.fromkeys(paths):
        if not path.is_file():
            continue
        for line in path.read_text(errors="replace").splitlines():
            try:
                entry = json.loads(line)
            except ValueError:
                if re.search(rf"/pull/{pr}\b", line):
                    observations.append(dict(log=path.name, message=line))
                continue
            if isinstance(entry, dict):
                for run in entry.get("runs", []):
                    if run.get("head") == head or run.get("url", "").endswith(f"/pull/{pr}"):
                        observations.append(dict(log=path.name, result=run.get("result"),
                                                 stopped=entry.get("stopped")))
    return observations
