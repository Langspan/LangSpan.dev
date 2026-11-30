"""Told first (issue #897, part of #881): whether each session of a trial was
told of an interface change before its first write to a file the change
lists, from the coordinator's own event log, in its order (`seq`).

A change's files are those of its own worktree that mention a changed name
(`dependents`) and those each other worktree's scan finds
(`interface_dependents_found`). A file listed at any time counts, so a write
made before its worktree's scan found it is a miss, not out of scope. A
newer notice of the same file by the same session replaces the older one and
carries its files, as the coordinator does: the write needs the newest one
told. Told is any `interface_notices_told` (a briefing, between steps, or
the hold at admission, `via`) or `interface_alerted` (`via` "alert") before
the write's lease. The alert of the write itself is recorded after its lease,
so it is not before it. A session with no such write is out of
the invariant's scope. `held` counts the session's refused calls the hold
caused.

Run: python3 -I -B benchmarks/coordination/told_first.py MATRIX_DIR...
"""

import json
import sys
from pathlib import Path


def told_first(events):
    """Per session ID with a write to a listed file after a change by
    another session: that first write and whether it was told first. Also
    per session, `held`. EVENTS are the records of events.jsonl."""
    changes, files = [], {}
    for record in events:
        event = record["event"]
        if event["type"] == "interface_changed":
            notice = event["notice"]
            key = (notice["workspace_id"], notice["path"], notice.get("by_session"))
            changes.append((record["seq"], notice["notice_id"], key))
            listed = files.setdefault(key, set())
            listed.update((notice["workspace_id"], path) for path in notice["dependents"])
            listed.update((item["workspace_id"], item["path"]) for item in notice.get("elsewhere") or [])
        elif event["type"] == "interface_dependents_found":
            key = next((key for _, notice_id, key in changes if notice_id == event["notice_id"]), None)
            if key:
                files[key].update((item["workspace_id"], item["path"]) for item in event["files"])
    told, held, first = {}, {}, {}
    for record in events:
        event, seq = record["event"], record["seq"]
        if event["type"] in ("interface_notices_told", "interface_alerted"):
            session, via = event["session_id"], event.get("via", "alert")
            for notice_id in event["notice_ids"]:
                told.setdefault((session, notice_id), (seq, via))
            held[session] = held.get(session, 0) + (via == "admission")
        elif event["type"] == "lease_granted" and event["lease"]["session_id"] not in first:
            lease = event["lease"]
            session, written = lease["session_id"], {(lease["workspace_id"], path) for path in lease["paths"]}
            newest = {}
            for change_seq, notice_id, key in changes:
                if change_seq < seq and key[2] != session and written & files[key]:
                    newest[key] = (change_seq, notice_id)
            if newest:
                notices = [{"notice_id": notice_id, "changed_seq": change_seq, "told": told.get((session, notice_id))}
                           for change_seq, notice_id in newest.values()]
                first[session] = {"write_seq": seq, "paths": sorted(path for _, path in written),
                                  "notices": notices,
                                  "told_first": all(n["told"] and n["told"][0] < seq for n in notices)}
    return first, held


def trial(directory):
    """One trial's row: each session's role and its told_first result."""
    record = json.loads((directory / "record.json").read_text(encoding="utf-8"))
    log = directory / "events.jsonl"
    if not log.exists():
        # Its setup failed before a coordinator ran: listed, with no sessions.
        return {"trial": directory.name, "status": record["status"], "sessions": []}
    events = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
    first, held = told_first(events)
    workspaces = {}
    for item in events:
        if item["event"]["type"] == "session_registered":
            session = item["event"]["session"]
            workspaces[session["session_id"]] = session["workspace_id"]
    sessions = []
    for session_id, workspace in sorted(workspaces.items(), key=lambda item: item[1]):
        index = int(workspace.rsplit("-s", 1)[1])
        sessions.append(dict({"session": index, "role": record["tasks"][index - 1]["role"],
                              "held": held.get(session_id, 0)}, **first.get(session_id, {"write_seq": None})))
    return {"trial": directory.name, "status": record["status"], "sessions": sessions}


def main(paths):
    rows = [trial(found.parent) for path in paths for found in sorted(Path(path).glob("*/record.json"))]
    dependents = [s for row in rows for s in row["sessions"] if s["role"] != "changer"]
    in_scope = [s for s in dependents if s["write_seq"] is not None]
    for row in rows:
        print(json.dumps(row))
    print(json.dumps({"trials": len(rows), "dependents": len(dependents), "wrote_after_change": len(in_scope),
                      "told_first": sum(s["told_first"] for s in in_scope),
                      "out_of_scope": len(dependents) - len(in_scope),
                      "held_calls": sum(s["held"] for row in rows for s in row["sessions"])}))


if __name__ == "__main__":
    main(sys.argv[1:])
