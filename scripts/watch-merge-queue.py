from datetime import datetime, timezone
import json
import os
from pathlib import Path
from runpy import run_path
import subprocess
from urllib.parse import urlencode

hold = run_path(str(Path(__file__).with_name("trunk-hold.py")))
gh, api, require = (hold[name] for name in ("gh", "api", "require"))


def now():
    return datetime.now(timezone.utc).isoformat(timespec="milliseconds")


def receipt(result, **fields):
    print(json.dumps(dict(observed_at=now(), result=result, **fields)), flush=True)


def graph(query, **variables):
    args = ["api", "graphql", "-f", "query=" + query]
    for key, value in variables.items():
        args.extend(["-f", f"{key}={value}"])
    reply = gh(*args)
    require("errors" not in reply, "incomplete GraphQL response")
    return reply["data"]


def entries(branch):
    owner, repo = os.environ["GH_REPO"].split("/")
    query = """query($owner:String!,$repo:String!,$branch:String!,$after:String){
      repository(owner:$owner,name:$repo){mergeQueue(branch:$branch){entries(first:100,after:$after){
      pageInfo{hasNextPage endCursor} nodes{id pullRequest{id number headRefOid}}}}}}"""
    variables = dict(owner=owner, repo=repo, branch=branch)
    rows = []
    while True:
        page = graph(query, **variables)["repository"]["mergeQueue"]["entries"]
        rows.extend(page["nodes"])
        if page["pageInfo"]["hasNextPage"] is False:
            return rows
        cursor = page["pageInfo"]["endCursor"]
        require(cursor and cursor != variables.get("after"), "incomplete queue inventory")
        variables["after"] = cursor


def revoke(entry):
    pr = entry["pullRequest"]
    fields = dict(entry=entry["id"], pr=pr["number"], head=pr["headRefOid"])
    receipt("dequeue_requested", **fields)
    try:
        reply = graph("""mutation($pr:ID!){dequeuePullRequest(input:{id:$pr}){
          mergeQueueEntry{id pullRequest{id}}}}""", pr=pr["id"])
        ack = reply["dequeuePullRequest"]["mergeQueueEntry"]
        require(ack["id"] == entry["id"] and ack["pullRequest"]["id"] == pr["id"],
                "dequeue acknowledgement differs from request")
        receipt("dequeued", **fields)
    except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        receipt("unconfirmed_dequeue", error=str(error), **fields)
    query = """query($pr:ID!){node(id:$pr){... on PullRequest{
      id state mergeCommit{oid} mergedAt mergeQueueEntry{id}}}}"""
    state = graph(query, pr=pr["id"])["node"]
    require(state["id"] == pr["id"], "wrong pull request in reconciliation")
    if state["state"] == "MERGED":
        receipt("already_merged", commit=hold["oid"](state["mergeCommit"]["oid"]),
                merged_at=state["mergedAt"], **fields)
        return False
    require(state["state"] in ("CLOSED", "OPEN") and state["mergeQueueEntry"] is None,
            "dequeue still unconfirmed")
    receipt("confirmed_absent", **fields)
    return True


def recent_merges(branch, since):
    page = 1
    while True:
        params = urlencode(dict(base=branch, state="closed", sort="updated", direction="desc",
                                per_page=100, page=page))
        pulls = api("pulls?" + params)
        require(isinstance(pulls, list), "unreadable merged pull request history")
        for pr in pulls:
            if instant(pr["updated_at"]) < since:
                return
            if pr["merged_at"] and instant(pr["merged_at"]) >= since:
                yield pr
        if len(pulls) < 100:
            return
        page += 1


def instant(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def watch():
    since = instant(now())
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    trigger = event.get("workflow_run", {})
    issue = event.get("issue", {})
    force = trigger.get("conclusion") in ("failure", "cancelled", "timed_out", "action_required",
                                          "startup_failure", "stale", "neutral", "skipped")
    if force:
        since = instant(trigger["updated_at"])
        try:
            run_id, attempt = trigger["id"], trigger["run_attempt"]
            inventory = api(f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100")
            require(len(inventory["jobs"]) == inventory["total_count"], "partial failure inventory")
            for job in inventory["jobs"]:
                if job["conclusion"] in ("failure", "timed_out", "cancelled") and job["completed_at"]:
                    since = min(since, instant(job["completed_at"]))
        except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            receipt("unknown_failure_time", error=str(error))
            since = instant(trigger["run_started_at"])
    if any(label["name"] == "trunk-red" for label in issue.get("labels", [])):
        force = True
        since = min(since, instant(issue["created_at"]))
    unknown = False
    try:
        report = hold["open_report"]()
        if report is not None:
            since = min(since, instant(report["created_at"]))
            receipt("open_report", issue=report["html_url"])
        elif not force:
            policy = json.loads((Path(os.environ["POLICY_ROOT"]) / ".langspan/promotion.json").read_text())
            hold["push_proof"](hold["tip"]("trunk"), policy)
            return
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError) as error:
        receipt("unreadable_health", error=str(error))
        unknown = True
    branch = os.environ["QUEUE_BRANCH"]
    receipt("hold_detected", branch=branch, history_since=since.isoformat())
    clean = True
    for entry in entries(branch):
        try:
            if not revoke(entry):
                clean = False
        except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            receipt("unresolved_entry", entry=entry["id"], error=str(error))
            clean = False
    require(not entries(branch), "queue still contains entries")
    for pr in recent_merges(branch, since):
        receipt("already_merged", pr=pr["number"], commit=hold["oid"](pr["merge_commit_sha"]),
                merged_at=pr["merged_at"])
        clean = False
    require(clean and not unknown, "review recorded merges or unresolved evidence")
    receipt("queue_observed_empty", branch=branch)


if __name__ == "__main__":
    watch()
