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


def write(name, value):
    (directory / (name + ".json")).write_text(json.dumps(value))


def finish():
    if read("entry") is None:
        sys.exit(1)
    subprocess.run(["git", "-C", remote, "update-ref", "refs/heads/main", ref("group"), ref("main")], check=True)
    write("merged", ref("group"))
    write("entry", None)


def graphql():
    query = next(arg for arg in args if arg.startswith("query="))
    pr = dict(id="PR7", number=7, isCrossRepository=False, headRefOid=read("open")[0]["headRefOid"], headRefName=read("open")[0]["headRefName"])
    row = dict(id="ENTRY", baseCommit={"oid": ref("main")}, headCommit={"oid":ref("group")}, pullRequest=pr)
    entry = read("entry")
    state = dict(**pr, baseRefOid=ref("main"), baseRefName="main",
                 mergeQueueEntry=entry, state="MERGED" if read("merged") else "OPEN",
                 mergedAt="2026-12-04T23:00:00Z" if read("merged") else None,
                 mergeCommit={"oid":read("merged")} if read("merged") else None)
    if "pullRequest(number:$n)" in query:
        assert "n=7" in args and "repo=shop" in args and "owner=acme" in args
        return {"repository":{"pullRequest":state}}
    if "enqueuePullRequest(input" in query:
        assert not entry and "pr=PR7" in args and "head="+pr["headRefOid"] in args
        assert "expectedHeadOid:$head" in query and not read("merged")
        write("entry", {"id":"ENTRY"})
        if (directory / "lose-enqueue-reply").exists():
            sys.exit(1)
        return {"enqueuePullRequest":{"mergeQueueEntry":row}}
    if "entries(first:" in query:
        assert "branch=main" in args
        return {"repository":{"mergeQueue":{"entries":{"nodes":[row] if entry else [],
                "pageInfo":{"hasNextPage":False, "endCursor":None}}}}}
    if "dequeuePullRequest(input" in query:
        assert "id:$pr" in query and "pr=PR7" in args
        if read("race"):
            finish()
            sys.exit(1)
        write("entry",None)
        return {"dequeuePullRequest":{"mergeQueueEntry":row}}
    if "node(id:$pr)" in query:
        return {"node":state}
    raise ValueError(args)


def github():
    head = ref("trunk")
    if args == ["finish"]:
        finish()
        return None
    if args[:2] == ["api", "graphql"]:
        return {"data":graphql()}
    if args[0] == "api" and "actions/variables/" in args[1]:
        return {"value":read("queue-branch")}
    if args[0] == "api" and "/git/ref/heads/" in args[1]:
        return {"object":{"sha":ref(args[1].rsplit("/",1)[1])}}
    if args[0] == "api" and "/issues?" in args[1]:
        return read("issues")
    if args[0] == "api" and "/pulls?" in args[1]:
        return ([dict(merged_at="2026-12-04T23:00:00Z", updated_at="2026-12-04T23:00:00Z",
                      number=7, merge_commit_sha=read("merged"))] if read("merged") else [])
    if args[0] == "api" and args[1].endswith("/actions/runs/43"):
        return dict(id=43, event="merge_group", head_sha=ref("group"), run_attempt=1,
                    path=".github/workflows/check.yml",head_repository={"full_name":"acme/shop"})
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
            if (directory / "entry.json").exists() and requested == read("open")[0]["headRefOid"]:
                run.update(id=44)
            else:
                run.update(conclusion="failure")
        return {"total_count": 1, "workflow_runs": [run]}
    if args[0] == "api" and "/attempts/1/jobs" in args[1]:
        jobs = [dict(name=name, run_id=42, head_sha=head, status="completed", conclusion="success") for name in read("jobs")]
        for job in jobs:
            job.update(read("job"))
            if "/runs/44/" in args[1]:
                job.update(run_id=44,head_sha=read("open")[0]["headRefOid"])
            if "/runs/43/" in args[1]:
                job.update(run_id=43,head_sha=ref("group"))
                job.update(read("group-job"))
        return {"total_count": len(jobs), "jobs": jobs}
    raise ValueError(args)


result = github()
if result is not None:
    print(json.dumps(result))
