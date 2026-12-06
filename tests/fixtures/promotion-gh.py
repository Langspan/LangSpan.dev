#!/usr/bin/env python3
import json
from pathlib import Path
import socket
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


def interrupt_at(phase):
    if (directory / "interrupt.json").exists() and read("interrupt") == phase:
        journal, = (directory.parent / "state/promote-follow").glob("*/state.json")
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as release:
            release.bind(str(directory / "replay.sock"))
            release.settimeout(30)
            write("interrupted", json.loads(journal.read_bytes()))
            release.recv(16)
        sys.exit(1)


def finish():
    if read("entry") is None:
        sys.exit(1)
    subprocess.run(["git", "-C", remote, "update-ref", "refs/heads/main", ref("group"), ref("main")], check=True)
    write("merged", ref("group"))
    write("entry", None)


def graphql():
    query = next(arg for arg in args if arg.startswith("query="))
    open_pr = next(iter(read("open")), {})
    pr = dict(id="PR7", number=7, isCrossRepository=False, headRefOid=open_pr.get("headRefOid"), headRefName=open_pr.get("headRefName"))
    row = dict(id="ENTRY", baseCommit={"oid": ref("main")}, headCommit={"oid":ref("group")}, pullRequest=pr)
    entry = read("entry")
    state = dict(**pr, baseRefOid=ref("main"), baseRefName="main",
                 mergeQueueEntry=entry, state="MERGED" if read("merged") else "OPEN",
                 mergedAt="2026-12-04T23:00:00Z" if read("merged") else None,
                 mergeCommit={"oid":read("merged")} if read("merged") else None)
    if "pullRequest(number:$n)" in query:
        assert "n=7" in args and "repo=shop" in args and "owner=acme" in args
        state["commits"] = {"nodes":[{"commit":{"oid":pr["headRefOid"],"statusCheckRollup":{"state":"SUCCESS"}}}]}
        return {"repository":{"pullRequest":state}}
    if "enqueuePullRequest(input" in query:
        assert not entry and "pr=PR7" in args and "head="+pr["headRefOid"] in args
        assert "expectedHeadOid:$head" in query and not read("merged")
        interrupt_at("before enqueue")
        write("entry", {"id":"ENTRY"})
        write("enqueue-count", (read("enqueue-count") if (directory / "enqueue-count.json").exists() else 0) + 1)
        interrupt_at("after enqueue")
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
        if (directory / "readback-offline").exists():
            sys.exit(1)
        return {"dequeuePullRequest":{"mergeQueueEntry":row}}
    if "node(id:$pr)" in query:
        if (directory / "readback-offline").exists():
            sys.exit(1)
        return {"node":state}
    raise ValueError(args)


def github():
    head = ref("trunk")
    if args[0] == "api" and "/git/matching-refs/" in args[1]:
        prefix = "refs/" + args[1].split("/git/matching-refs/")[1]
        refs = subprocess.check_output(["git", "-C", remote, "for-each-ref",
            "--format=%(refname) %(objectname)"], text=True).splitlines()
        rows = [dict(ref=name, object={"sha": sha, "type":"commit"}) for name, sha in
                (line.split() for line in refs) if name.startswith(prefix)]
        return [rows] if "--slurp" in args else rows
    if args[0] == "api" and args[1].endswith("/git/refs"):
        name = next(arg[4:] for arg in args if arg.startswith("ref="))
        sha = next(arg[4:] for arg in args if arg.startswith("sha="))
        subprocess.run(["git", "-C", remote, "update-ref", name, sha, "0" * 40], check=True)
        return dict(ref=name, object={"sha": sha})
    if args[0] == "api" and "/git/refs/" in args[1] and args[2:] == ["-X", "DELETE"]:
        name = "refs/" + args[1].split("/git/refs/")[1]
        subprocess.run(["git", "-C", remote, "update-ref", "-d", name], check=True)
        interrupt_at("after intent delete")
        return None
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
    if args[0] == "api" and args[1].endswith("/pulls/7"):
        return dict(number=7, state="closed" if read("merged") else "open",
                    head={"sha":read("open")[0]["headRefOid"]}, merged_at=read("merged"),
                    merge_commit_sha=read("merged"))
    if args[0] == "api" and "/pulls?" in args[1]:
        if "state=open" in args[1]:
            return [dict(number=p["number"], draft=False) for p in read("open")]
        if (directory / "advance-after-history").exists():
            (directory / "advance-after-history").unlink()
            write("entry", {"id":"ENTRY"})
            finish()
            return []
        return ([dict(merged_at="2026-12-04T23:00:00Z", updated_at="2026-12-04T23:00:00Z",
                      number=7, merge_commit_sha=read("merged"))] if read("merged") else [])
    if args[0] == "api" and args[1].endswith("/actions/runs/43"):
        return dict(id=43, event="merge_group", head_sha=ref("group"), run_attempt=1,
                    path=".github/workflows/check.yml",head_repository={"full_name":"acme/shop"})
    if args[:2] == ["issue", "list"]:
        return read("issues")
    if args[:2] == ["pr", "list"]:
        if args[args.index("--json") + 1] == "number,headRefName,isCrossRepository,autoMergeRequest":
            return read("armed")
        if args[args.index("--state") + 1] == "merged":
            rows = read("merged-list") if (directory / "merged-list.json").exists() else []
        else:
            rows = [] if (directory / "merged-list.json").exists() and read("merged") else read("open")
            if (directory / "other-open.json").exists():
                rows = read("other-open") + rows
        if "--head" in args and (directory / "other-open.json").exists():
            rows = [pr for pr in rows if not pr.get("isCrossRepository") and
                    pr.get("headRefName") == args[args.index("--head") + 1]]
        return rows[:int(args[args.index("-L") + 1])] if "-L" in args else rows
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
    if args[0] == "api" and "/actions/runs?created=" in args[1]:
        runs = [{"id":43,"run_attempt":1}] if (directory/"entry.json").exists() and read("entry") else []
        if (directory / "inventory.json").exists():
            runs = read("inventory")
        return [{"total_count":len(runs),"workflow_runs":runs}]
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
