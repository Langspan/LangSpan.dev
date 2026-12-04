#!/usr/bin/env python3
import json
from pathlib import Path
import subprocess
import sys

directory = Path(__file__).parent
remote = directory.parent / "hub.git"
args = sys.argv[1:]
with (directory / "requests").open("a") as log:
    print(json.dumps(args), file=log)


def read(name):
    return json.loads((directory / (name + ".json")).read_text())


def ref(name):
    return subprocess.check_output(["git", "-C", remote, "rev-parse", name], text=True).strip()


def github():
    head = ref("trunk")
    if args[:2] == ["issue", "list"]:
        return read("issues")
    if args[:2] == ["pr", "list"]:
        if args[args.index("--state") + 1] == "merged":
            return []
        if "autoMergeRequest" in args[args.index("--json") + 1]:
            return read("armed")
        return read("open")
    if "--disable-auto" in args:
        (directory / "armed.json").write_text("[]")
        return None
    if args[:2] == ["pr", "close"]:
        (directory / "open.json").write_text("[]")
        return None
    if args[:2] == ["pr", "create"]:
        print("https://github.com/acme/shop/pull/8")
        return None
    if args[:2] == ["pr", "edit"]:
        return None
    if args[0] == "api" and "/rules/branches/" in args[1]:
        return read("rules")
    if args[0] == "api" and "/actions/workflows/" in args[1]:
        run = dict(id=42, path=".github/workflows/check.yml", head_sha=head, head_branch="trunk",
                   repository={"full_name": "acme/shop"}, head_repository={"full_name": "acme/shop"}, status="completed", conclusion="success",
                   run_attempt=1, event="push")
        requested = args[1].split("head_sha=")[1].split("&")[0]
        run.update(head_sha=requested)
        run.update(read("run"))
        if requested != head:
            run.update(conclusion="failure")
        return {"total_count": 1, "workflow_runs": [run]}
    if args[0] == "api" and "/attempts/1/jobs" in args[1]:
        jobs = [dict(name=name, run_id=42, head_sha=head, status="completed", conclusion="success") for name in read("jobs")]
        for job in jobs:
            job.update(read("job"))
        return {"total_count": len(jobs), "jobs": jobs}
    raise ValueError(args)


result = github()
if result is not None:
    print(json.dumps(result))
