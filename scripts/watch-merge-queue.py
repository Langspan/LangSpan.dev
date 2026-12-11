from datetime import datetime, timezone
import json
import os
from pathlib import Path
from runpy import run_path
import subprocess
from urllib.parse import urlencode

hold = run_path(str(Path(__file__).with_name("trunk-hold.py")))
ledger = run_path(str(Path(__file__).with_name("queue-receipts.py")))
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
    ledger["requested"](entry)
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
        ledger["save"](ledger["namespace"]("unconfirmed_dequeue") + ledger["key"](entry), pr["headRefOid"])
    return readback(entry)


def readback(entry):
    pr = entry["pullRequest"]
    fields = dict(entry=entry["id"], pr=pr["number"], head=pr["headRefOid"])
    query = """query($pr:ID!){node(id:$pr){... on PullRequest{
      id state headRefOid mergeCommit{oid} mergedAt mergeQueueEntry{id}}}}"""
    state = graph(query, pr=pr["id"])["node"]
    require(state["id"] == pr["id"], "wrong pull request in reconciliation")
    if state["state"] == "MERGED":
        if hold["oid"](state["headRefOid"]) != pr["headRefOid"]:
            receipt("later_head_merged", pr=pr["number"], head=state["headRefOid"],
                    commit=hold["oid"](state["mergeCommit"]["oid"]), merged_at=state["mergedAt"])
            ledger["resolved"](entry, "confirmed_absent", pr["headRefOid"])
            receipt("confirmed_absent", **fields)
            return False
        ledger["resolved"](entry, "already_merged", hold["oid"](state["mergeCommit"]["oid"]))
        receipt("already_merged", commit=hold["oid"](state["mergeCommit"]["oid"]),
                merged_at=state["mergedAt"], **fields)
        return False
    current = state["mergeQueueEntry"]
    require(state["state"] in ("CLOSED", "OPEN") and
            (current is None or (current["id"] and current["id"] != entry["id"])),
            "dequeue still unconfirmed")
    ledger["resolved"](entry, "confirmed_absent", pr["headRefOid"])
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


def settle_enqueue(attempt, head, prefix):
    number = int(attempt.removeprefix(prefix).split("/")[0])
    pr = api(f"pulls/{number}")
    require(pr["number"] == number and pr["state"] in ("open", "closed"), "unknown admission target")
    current = hold["oid"](pr["head"]["sha"])
    if pr["state"] == "open" and current == head:
        return False
    result = "merged" if pr["merged_at"] and current == head else "disarmed"
    oid = hold["oid"](pr["merge_commit_sha"]) if result == "merged" else head
    ledger["save"](attempt.replace("/enqueue/", "/enqueue_" + result + "/"), oid)
    ledger["remove"](attempt)
    receipt("enqueue_" + result, attempt=attempt, pr=number, head=head, commit=oid)
    return True


def trunk_pending(sha, policy):
    runs = api(f"actions/workflows/{policy['workflow']}/runs?event=push&head_sha={sha}&per_page=2")
    rows = runs["workflow_runs"]
    if runs["total_count"] == 0 and rows == []:
        return True
    return (runs["total_count"] == 1 and len(rows) == 1 and rows[0]["head_branch"] == "trunk"
            and rows[0]["status"] != "completed")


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
    healthy = False
    report = None
    try:
        report = hold["open_report"]()
        if report is not None:
            since = min(since, instant(report["created_at"]))
            receipt("open_report", issue=report["html_url"])
        elif not force:
            policy = json.loads((Path(os.environ["POLICY_ROOT"]) / ".langspan/promotion.json").read_text())
            trunk = hold["tip"]("trunk")
            if trunk_pending(trunk, policy):
                receipt("pending", commit=trunk, reason="trunk CI has not finished; the next run re-evaluates")
            else:
                hold["push_proof"](trunk, policy)
            healthy = True
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError) as error:
        receipt("unreadable_health", error=str(error))
        unknown = True
    branch = os.environ["QUEUE_BRANCH"]
    if not healthy:
        receipt("stopping", branch=branch, history_since=since.isoformat(), recovery_owner="repository owner")
        receipt("hold_detected", branch=branch, history_since=since.isoformat())
    pending = list(ledger["pending"]())
    prefix = ledger["namespace"]("enqueue")
    attempts = ledger["matching"](prefix)
    for attempt, head in list(attempts.items()):
        try:
            if settle_enqueue(attempt, head, prefix):
                del attempts[attempt]
        except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            receipt("unreadable_enqueue", attempt=attempt, head=head, error=str(error))
            unknown = True
    if healthy and not pending:
        require(not unknown, "review unresolved enqueue receipts")
        return
    if healthy:
        receipt("stopping", branch=branch, history_since=since.isoformat(), recovery_owner="repository owner")
    for attempt, head in attempts.items():
        receipt("outstanding_enqueue", attempt=attempt, head=head)
    clean = True
    visible = {e["id"]: e for e in entries(branch)}
    for entry in pending:
        if entry["id"] in visible:
            continue
        try:
            receipt("retry_readback", entry=entry["id"])
            if not readback(entry):
                clean = False
        except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            receipt("unresolved_entry", entry=entry["id"], error=str(error))
            clean = False
    owed = {e["id"] for e in pending}
    seen = set()
    while True:
        for entry in visible.values():
            if healthy and entry["id"] not in owed:
                continue
            if entry["id"] in seen:
                clean = False
                continue
            seen.add(entry["id"])
            try:
                if not revoke(entry):
                    clean = False
            except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
                receipt("unresolved_entry", entry=entry["id"], error=str(error))
                clean = False
        if healthy:
            break
        visible = {e["id"]: e for e in entries(branch)}
        if visible.keys() <= seen:
            clean = clean and not visible
            break
    if healthy:
        require(clean and not unknown, "review outstanding queue receipts")
        return
    history_base = hold["tip"](branch) if report is not None else None
    for pr in recent_merges(branch, since):
        receipt("already_merged", pr=pr["number"], commit=hold["oid"](pr["merge_commit_sha"]),
                merged_at=pr["merged_at"])
        clean = False
    require(clean and not unknown, "review recorded merges or unresolved evidence")
    receipt("queue_observed_empty", branch=branch)
    require(not attempts and not list(ledger["pending"]()), "outstanding admission or removal")
    if report is not None:
        params = urlencode(dict(base=branch, state="open", per_page=1))
        opened = api("pulls?" + params)
        require(isinstance(opened, list), "unreadable admission inventory")
        if opened:
            receipt("admission_unconfirmed", pr=opened[0]["number"],
                    reason="an open pull request can receive an independent enqueue")
            return
        require(not ledger["matching"](prefix) and not list(ledger["pending"]()),
                "queue obligations changed during reconciliation")
        require(hold["open_report"]() == report, "hold changed during reconciliation")
        current_base = hold["tip"](branch)
        if current_base != history_base:
            receipt("base_changed_during_reconciliation", branch=branch, before=history_base, after=current_base)
            raise ValueError("base changed during the history scan; reconcile the new tip")
        receipt("hold_effective", branch=branch, base=current_base, issue=report["html_url"])


if __name__ == "__main__":
    watch()
