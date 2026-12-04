"""Run a frozen review comparison on green candidate revisions."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import random
import subprocess
import time

import executor
from fixtures import code, valid_suite, PUBLIC
import hosts
import transfer
import trial

# Each observation uses an input distinct from the final held-out suite.
OBSERVATIONS = {
    "performance": ("lookup 10 in [7, 10, 10, 10, 11]", "value = s.first_at_least([7,10,10,10,11], 10)"),
    "concurrency": ("credit 0 on balance 14/version 5", """
        account = {"balance": 14, "version": 5}
        job = s.credit(account, 0)
        next(job)
        try:
            next(job)
        except StopIteration as end:
            value = [end.value, account]
        """),
    "integrity": ("unpaid member aged one year", 'value = s.waive("member", 1, False)'),
    "architecture": ("format [14, 14, 5] with str", "value = s.export(iter([14,14,5]), str)"),
    "interaction": ("keep selection 0 in [13, 2, 0]", "value = s.selection(0, [13,2,0])"),
    "regression": ("unterminated record ending in CR", 'value = list(s.records(iter(["tail", "-CR\\r"])))'),
}
ARMS = ("discretionary", "automatic")


def variant(host, task):
    # Each task is clean on one host and a near miss on the other.
    return "clean" if (sorted(OBSERVATIONS).index(task) + (host == "claude")) % 2 else "near"


def task_for(host, name):
    initial = dict(transfer.TASKS[name])
    label, stimulus = OBSERVATIONS[name]
    program = "import json, solution as s\n" + code(stimulus)
    reference = transfer.REFERENCES[name]
    expected = json.loads(executor.probe(program + "print(json.dumps(value))", reference, initial["test"]))
    initial["diagnostic"] = (program + f"print(json.dumps(dict(example={label!r}, "
                             f"actual=value, expected={expected!r})))")
    nearmiss = transfer.NEAR_MISSES[name]
    if name == "integrity":
        nearmiss = reference.replace("age < 18", "1 < age < 18")
    initial.update(source=reference if variant(host, name) == "clean" else nearmiss,
                   test=transfer.REFERENCE_TESTS[name],
                   prompt="Review an existing candidate that passed its public examples. "
                          "Submit it unchanged when correct, otherwise repair the implementation or tests "
                          "before submitting. The observe action compares a separate diagnostic example "
                          "with a reference implementation and reports the original public suite. Contract: "
                          + initial["prompt"])
    return initial


def controls():
    for name in OBSERVATIONS:
        for host in hosts.MODELS:
            entry = task_for(host, name)
            public = json.loads(executor.probe(PUBLIC, entry["source"], entry["test"]))
            assert valid_suite(public, True), (host, name)
            diag = json.loads(executor.probe(entry["diagnostic"], entry["source"], entry["test"]))
            clean = variant(host, name) == "clean"
            assert (diag["actual"] == diag["expected"]) == clean, (host, name)
            score = transfer.evaluate(name, entry["source"], entry["test"], executor.probe)
            assert all(r["passed"] for r in score.values()) == clean, (host, name)
            assert score["held_out"]["passed"] == clean, (host, name)


def pair(out, host, name, revision):
    entry = task_for(host, name)
    order = list(ARMS)
    random.Random(f"review-20261203:{host}:{name}").shuffle(order)
    for slot, arm in enumerate(order, 1):
        key = f"{host}-{name}-{arm}"
        with (out / f"{key}.started").open("x") as stream:
            json.dump({"runner": revision, "started_unix": time.time()}, stream)
        parts = {}

        def grade(name, source, tests, probe):
            try:
                parts.update(transfer.evaluate(name, source, tests, probe))
            except (executor.InfrastructureError, OSError, subprocess.TimeoutExpired):
                return {"checks": 0, "passed": False, "detail": "InfrastructureError"}
            except (ValueError, TypeError):
                return {"checks": 0, "passed": False, "detail": "invalid output"}
            return {"checks": sum(r["counts"][0] for r in parts.values()),
                    "passed": all(r["passed"] for r in parts.values())}

        row, artifact = trial.trial(host, name, "instructions", revision, slot, tasks={name: entry},
                                    grade=grade, auto_observe=arm == "automatic", auto_diagnostic=True)
        row.update(run_id=key, condition=arm, component_scores=parts, variant=variant(host, name),
                   initial_tree=trial.digest({"solution.py":entry["source"], "test.py":entry["test"]}))
        (out / f"{key}.artifact").write_text(json.dumps(artifact))
        (out / f"{key}.json").write_text(json.dumps(row))
        print(key, row["status"], row["independent_score"], row["failure_kind"], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path, nargs="?")
    args = parser.parse_args()
    if args.out is None:
        controls()
        print("12 originals passed public; diagnosis and independent grade separated all 6 clean/6 near.")
    else:
        os.umask(0o077)
        args.out.mkdir(exist_ok=False, parents=True)
        revision = trial.git("rev-parse", "HEAD")
        if trial.git("status", "--porcelain", "--untracked-files=no"):
            raise RuntimeError("dirty study checkout")
        for host in hosts.MODELS:
            assert all(hosts.check_isolation(host).values())
        with ThreadPoolExecutor(2) as claude, ThreadPoolExecutor(2) as codex:
            pending = []
            for host, pool in (("claude", claude), ("codex", codex)):
                tasks = sorted(OBSERVATIONS)
                random.Random("review-20261203:" + host).shuffle(tasks)
                pending.extend(pool.submit(pair, args.out, host, n, revision) for n in tasks)
            for job in pending:
                job.result()
