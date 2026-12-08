import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import re
import sqlite3

from usage import read_usage
from receipts import CANDIDATE, slot_problems

LIMIT = 20_000_000
ESTIMATE = 722_170
SCHEDULE = [(bundle, arm) for repetition in range(3) for index, bundle in enumerate("ISOM")
            for arm in ("AB" if (index + repetition) % 2 == 0 else "BA")]


def summary(data, directory):
    slots = data["slots"]
    costs = [row["tokens"] for row in slots]
    remaining = LIMIT - sum(costs)
    pairs = [a + b for a, b in zip(costs[::2], costs[1::2])]
    estimate = max([2 * ESTIMATE, *pairs])
    remaining_pairs = len(SCHEDULE) // 2 - len(pairs)
    margin = estimate if remaining_pairs else 0
    projection = remaining_pairs * estimate + margin
    if len(costs) % 2:
        projection -= min(costs[-1], estimate)
    reasons = list(data.get("stop_reasons", []))
    for row in slots:
        prefix = f"slot {row['slot']}: "
        if row["status"] == "open":
            reasons.append(prefix + "open slot")
        elif not row["settled"]:
            reasons.append(prefix + "unreconciled usage")
        else:
            evidence = directory / f"slot-{row['slot']:02d}"
            reasons.extend(prefix + problem for problem in slot_problems(evidence, row, data["harness"]))
    if len(slots) == len(SCHEDULE):
        reasons.append("all 24 slots consumed")
    elif remaining < estimate:
        reasons.append("the full pair allowance exceeds remaining tokens")
    elif remaining < estimate + margin:
        reasons.append("insufficient allowance for next pair and in-flight margin")
    if len(pairs) >= 2 and remaining < projection:
        reasons.append("insufficient allowance for remaining pairs and in-flight margin")
    decision = "continue" if len(pairs) >= 2 else "pending"
    if reasons:
        decision = "stop"
    return dict(data, spent=sum(costs), remaining=remaining, pair_estimate=estimate, projected=projection,
                checkpoint=decision, reasons=reasons)


class Campaign:
    def __init__(self, directory):
        self.path = Path(directory).resolve() / "crew-1325.sqlite3"
        if not self.path.is_file():
            raise ValueError("initialize this crew campaign first")

    @classmethod
    def create(cls, directory, candidate, harness):
        if not all(re.fullmatch("[0-9a-f]{40}", sha) for sha in (candidate, harness)):
            raise ValueError("freeze both full Git commit IDs first")
        if candidate != CANDIDATE["candidate"]:
            raise ValueError("candidate differs from checked freeze")
        directory = Path(directory)
        directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        path = directory / "crew-1325.sqlite3"
        path.touch(mode=0o600, exist_ok=False)
        with closing(sqlite3.connect(path)) as connection, connection:
            connection.execute("CREATE TABLE crew (data TEXT NOT NULL)")
            connection.execute("INSERT INTO crew VALUES (?)", (json.dumps(dict(candidate=candidate, harness=harness,
                                                                                slots=[])),))
        return cls(directory)

    @contextmanager
    def edit(self):
        with closing(sqlite3.connect(self.path)) as connection, connection:
            connection.execute("BEGIN IMMEDIATE")
            data = json.loads(connection.execute("SELECT data FROM crew").fetchone()[0])
            yield data
            connection.execute("UPDATE crew SET data=?", (json.dumps(data),))

    def status(self):
        with closing(sqlite3.connect(self.path)) as connection:
            return summary(json.loads(connection.execute("SELECT data FROM crew").fetchone()[0]), self.path.parent)

    def start(self):
        with self.edit() as data:
            state = summary(data, self.path.parent)
            if state["reasons"]:
                raise ValueError("; ".join(state["reasons"]))
            slots = data["slots"]
            bundle, arm = SCHEDULE[len(slots)]
            row = dict(slot=len(slots)+1, bundle=bundle, arm=arm, status="open", first=0, repair=0,
                       evaluation=0, rescue=0, reconciliation=0, tokens=0, threads={}, settled=False, usd=None)
            slots.append(row)
            return row

    def observe(self, slot, phase, threads):
        if phase not in ("first", "repair", "evaluation", "rescue") or not threads:
            raise ValueError("specify an observed phase and its threads")
        with self.edit() as data:
            row = current(data, slot)
            for identity, meter in threads.items():
                fields = ("input", "cached_input", "output")
                previous = row["threads"].get(identity, dict.fromkeys(fields, 0))
                if any(type(meter[k]) is not int or meter[k] < previous[k] for k in fields):
                    raise ValueError("invalid or decreasing thread meter")
                if meter["cached_input"] > meter["input"]:
                    raise ValueError("cache exceeds inclusive input")
                delta = sum(meter[k] - previous[k] for k in ("input", "output"))
                if phase == "first" and identity not in row.setdefault("first_threads", []):
                    row["first_threads"].append(identity)
                if phase == "repair" and delta and identity not in row.setdefault("repair_threads", []):
                    row["repair_threads"].append(identity)
                row[phase] += delta
                row["tokens"] += delta
                row["threads"][identity] = meter

    def close(self, slot, status, total, receipt):
        if status not in ("completed", "failed", "interrupted"):
            raise ValueError("invalid terminal status")
        with self.edit() as data:
            row = current(data, slot)
            row["status"] = status
            settle(row, total, receipt)

    def reconcile(self, slot, total, receipt):
        with self.edit() as data:
            row = current(data, slot, require_open=False)
            if row["status"] == "open" or row["settled"] or total is None:
                raise ValueError("expected a closed slot with missing usage")
            settle(row, total, receipt)

    def stop(self, reason):
        if not reason.strip():
            raise ValueError("record the stop reason")
        with self.edit() as data:
            data.setdefault("stop_reasons", []).append(reason)


def current(data, slot, require_open=True):
    if not data["slots"] or slot != data["slots"][-1]["slot"]:
        raise ValueError("slot does not match current admission")
    row = data["slots"][-1]
    if require_open and row["status"] != "open":
        raise ValueError("slot already closed")
    return row


def settle(row, total, receipt):
    if not receipt.strip():
        raise ValueError("record usage evidence or the reason it is missing")
    if total is not None:
        if type(total) is not int or total < row["tokens"]:
            raise ValueError("settlement below observed usage")
        row.update(reconciliation=total-row["tokens"], tokens=total, settled=True)
    row["receipt"] = receipt


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    commands = parser.add_subparsers(dest="command", required=True)
    init = commands.add_parser("init")
    init.add_argument("candidate")
    init.add_argument("harness")
    for name in ("start", "status"):
        commands.add_parser(name)
    observe = commands.add_parser("observe")
    observe.add_argument("slot", type=int)
    observe.add_argument("phase")
    observe.add_argument("transcripts", type=Path, nargs="+")
    for name in ("close", "reconcile"):
        command = commands.add_parser(name)
        command.add_argument("slot", type=int)
        if name == "close":
            command.add_argument("status")
        command.add_argument("--total", type=int, required=name == "reconcile")
        command.add_argument("--receipt", required=True)
    commands.add_parser("stop").add_argument("reason")
    args = parser.parse_args()
    if args.command == "init":
        book = Campaign.create(args.directory, args.candidate, args.harness)
    else:
        book = Campaign(args.directory)
        if args.command == "observe":
            book.observe(args.slot, args.phase, read_usage(args.transcripts)["threads"])
        elif args.command == "start":
            print(json.dumps(book.start()))
            return
        elif args.command == "stop":
            book.stop(args.reason)
        elif args.command == "close":
            book.close(args.slot, args.status, args.total, args.receipt)
        elif args.command == "reconcile":
            book.reconcile(args.slot, args.total, args.receipt)
    print(json.dumps(book.status(), indent=2))


if __name__ == "__main__":
    main()
