"""Run the frozen two-arm transfer matrix. Retain private artifacts outside the repository."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import random
import subprocess
import time

import executor
import hosts
import transfer
import trial


def run_pair(out, host, task, revision):
    arms = ["instructions", "preflight"]
    random.Random(f"transfer-20261203:{host}:{task}").shuffle(arms)
    for slot, arm in enumerate(arms, 1):
        key = f"{host}-{task}-{arm}"
        started = out / f"{key}.started"
        with started.open("x") as stream:
            json.dump({"runner": revision, "started_unix": time.time()}, stream)
        breakdown = {}

        def score(name, source, tests, probe):
            try:
                breakdown.update(transfer.evaluate(name, source, tests, probe))
            except (executor.InfrastructureError, OSError, subprocess.TimeoutExpired):
                return {"passed": False, "checks": 0, "detail": "InfrastructureError"}
            except (ValueError, TypeError):
                return {"passed": False, "checks": 0, "detail": "unusable candidate output"}
            return {"passed": all(r["passed"] for r in breakdown.values()),
                    "checks": sum(r["counts"][0] for r in breakdown.values()
                                  if isinstance(r["counts"], list) and r["counts"] and
                                  type(r["counts"][0]) is int and r["counts"][0] > 0)}

        row, artifact = trial.trial(host, task, "instructions", revision, slot, tasks=transfer.TASKS,
                                    grade=score, auto_observe=arm == "preflight")
        row.update(run_id=key, condition=arm, component_scores=breakdown)
        (out / f"{key}.artifact").write_text(json.dumps(artifact))
        (out / f"{key}.json").write_text(json.dumps(row))
        print(key, row["status"], row["independent_score"], row["failure_kind"], flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    args.out.mkdir(exist_ok=False, parents=True)
    revision = trial.git("rev-parse", "HEAD")
    if trial.git("status", "--porcelain", "--untracked-files=no"):
        raise RuntimeError("run from a clean frozen tree")
    # Each host gets two concurrent task pairs. Arms run sequentially within pairs.
    with ThreadPoolExecutor(max_workers=2) as claude, ThreadPoolExecutor(max_workers=2) as codex:
        jobs = []
        for host, pool in (("claude", claude), ("codex", codex)):
            isolation = hosts.check_isolation(host)
            if not all(isolation.values()):
                raise RuntimeError(f"{host} confinement control failed")
            tasks = sorted(transfer.TASKS)
            random.Random("transfer-20261203:" + host).shuffle(tasks)
            for task in tasks:
                jobs.append(pool.submit(run_pair, args.out, host, task, revision))
        for job in jobs:
            job.result()


if __name__ == "__main__":
    main()
