import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import re
import sqlite3

from usage import read_usage

LIMIT = 20_000_000
ESTIMATE = 722_170
SCHEDULE = [(bundle, arm) for repetition in range(3) for index, bundle in enumerate("ISOM")
            for arm in ("AB" if (index + repetition) % 2 == 0 else "BA")]


def summary(data):
    slots = data["slots"]
    spent = sum(row["tokens"] for row in slots)
    estimate = 2 * ESTIMATE
    checkpoint = "pending"
    if len(slots) >= 4 and all(row["status"] != "open" and row["settled"] for row in slots[:4]):
        costs = [row["tokens"] for row in slots[:4]]
        estimate = max(estimate, sum(costs[:2]), sum(costs[2:]))
        checkpoint = "review" if 10 * estimate <= LIMIT - sum(costs) else "stop"
        if data.get("review"):
            checkpoint = "resumed"
    return dict(data, spent=spent, remaining=LIMIT-spent, pair_estimate=estimate, checkpoint=checkpoint)


class Campaign:
    def __init__(self, directory):
        self.path = Path(directory).resolve() / "crew-1325.sqlite3"
        if not self.path.is_file():
            raise ValueError("initialize this crew campaign first")

    @classmethod
    def create(cls, directory, candidate, harness):
        if not all(re.fullmatch("[0-9a-f]{40}", sha) for sha in (candidate, harness)):
            raise ValueError("freeze both full Git commit IDs first")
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
            return summary(json.loads(connection.execute("SELECT data FROM crew").fetchone()[0]))

    def start(self):
        with self.edit() as data:
            state = summary(data)
            slots = data["slots"]
            if any(row["status"] == "open" for row in slots):
                raise ValueError("open slot: settle its usage first")
            if any(not row["settled"] for row in slots):
                raise ValueError("unreconciled usage: obtain the provider receipt")
            if len(slots) >= len(SCHEDULE):
                raise ValueError("all 24 slots consumed")
            if state["checkpoint"] in ("review", "stop"):
                raise ValueError("checkpoint: stop and report the projection")
            if state["remaining"] < state["pair_estimate"]:
                raise ValueError("the full pair allowance exceeds remaining tokens")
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

    def resume(self, receipt):
        with self.edit() as data:
            if summary(data)["checkpoint"] != "review" or not receipt.strip():
                raise ValueError("cannot fit or checkpoint is not ready for review")
            data["review"] = receipt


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
    commands.add_parser("resume").add_argument("receipt")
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
        elif args.command == "resume":
            book.resume(args.receipt)
        elif args.command == "close":
            book.close(args.slot, args.status, args.total, args.receipt)
        elif args.command == "reconcile":
            book.reconcile(args.slot, args.total, args.receipt)
    print(json.dumps(book.status(), indent=2))


if __name__ == "__main__":
    main()
