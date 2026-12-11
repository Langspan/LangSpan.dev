import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import quote


def gh(*args):
    result = subprocess.check_output(["gh", *args], text=True, timeout=30)
    return json.loads(result)


def api(path):
    return gh("api", f"repos/{os.environ['GH_REPO']}/{path}")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def oid(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{40}", value), "missing commit OID")
    return value


def open_report():
    issues = api("issues?state=open&labels=trunk-red&sort=created&direction=asc&per_page=1")
    require(isinstance(issues, list), "unreadable trunk-red inventory")
    if not issues:
        return None
    report = issues[0]
    require(isinstance(report, dict) and report.get("html_url") and report.get("created_at"),
            "unreadable trunk-red report")
    return report


def full_jobs(run, sha, event, policy):
    require(run["event"] == event and run["head_sha"] == sha and run["run_attempt"] == 1
            and run["path"] == ".github/workflows/" + policy["workflow"]
            and run["head_repository"]["full_name"].lower() == os.environ["GH_REPO"].lower(),
            f"wrong workflow, attempt or candidate for {sha}")
    run_id = run["id"]
    inventory = api(f"actions/runs/{run_id}/attempts/1/jobs?per_page=100")
    jobs = inventory["jobs"]
    required = policy["jobs"]
    require(isinstance(required, list) and required and isinstance(jobs, list)
            and len(jobs) == inventory["total_count"], "incomplete full job inventory")
    for name in required:
        matches = [j for j in jobs if j["name"] == name]
        require(len(matches) == 1 and matches[0]["run_id"] == run_id
                and matches[0]["head_sha"] == sha and matches[0]["status"] == "completed"
                and matches[0]["conclusion"] == "success", f"missing exact pass for {name} on {sha}")


def tip(branch):
    return oid(api("git/ref/heads/" + quote(branch, safe=""))["object"]["sha"])


def push_proof(sha, policy):
    runs = api(f"actions/workflows/{policy['workflow']}/runs?event=push&head_sha={sha}&per_page=2")
    require(runs["total_count"] == 1 and len(runs["workflow_runs"]) == 1,
            f"missing unique push run for {sha}")
    run = runs["workflow_runs"][0]
    require(run["head_branch"] == "trunk" and run["status"] == "completed"
            and run["conclusion"] == "success", f"trunk has no completed pass on {sha}")
    full_jobs(run, sha, "push", policy)


def macos_postmerge_proof(sha):
    artifact_name = f"macos-postmerge-{sha}"
    listing = api(f"actions/artifacts?name={artifact_name}&per_page=100")
    artifacts = listing.get("artifacts") if isinstance(listing, dict) else None
    require(isinstance(artifacts, list), f"unreadable macos-postmerge artifacts for {sha}")
    repo = os.environ["GH_REPO"].lower()
    seen = set()
    for artifact in artifacts:
        if not isinstance(artifact, dict) or artifact.get("expired"):
            continue
        if artifact.get("name") != artifact_name:
            continue
        wf = artifact.get("workflow_run")
        run_id = wf.get("id") if isinstance(wf, dict) else None
        if not isinstance(run_id, int) or run_id in seen:
            continue
        seen.add(run_id)
        run = api(f"actions/runs/{run_id}")
        head_repo = run.get("head_repository") if isinstance(run, dict) else None
        head_name = (head_repo.get("full_name") or "").lower() if isinstance(head_repo, dict) else ""
        if (isinstance(run, dict)
                and run.get("path") == ".github/workflows/macos-postmerge.yml"
                and head_name == repo
                and run.get("head_branch") in ("main", "trunk")
                and run.get("event") in ("schedule", "workflow_dispatch")
                and run.get("status") == "completed"
                and run.get("conclusion") == "success"):
            return
    raise ValueError(
        f"missing green macos-postmerge run for {sha}; "
        f"start one with: gh workflow run macos-postmerge.yml -f sha={sha}"
    )


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def superseding_head(pr, current):
    """The newer head of the same open pull request that superseded this run's
    head, or None. A push onto the pull request cancels this run and starts
    one on the newer head, which judges it; anything else that changed (the
    base, the head's branch or repository, the state) is not a supersession."""
    head = current.get("head") if isinstance(current, dict) else None
    if not isinstance(head, dict) or not isinstance(head.get("repo"), dict):
        return None
    newer = head.get("sha")
    if (isinstance(newer, str) and re.fullmatch("[0-9a-f]{40}", newer)
            and newer != pr["head"]["sha"]
            and current.get("state") == "open"
            and current.get("number") == pr["number"]
            and head.get("ref") == pr["head"]["ref"]
            and head["repo"].get("full_name") == pr["head"]["repo"]["full_name"]
            and (current.get("base") or {}).get("ref") == pr["base"]["ref"]):
        return newer
    return None


def check():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    policy = json.loads((Path(os.environ["POLICY_ROOT"]) / ".langspan/promotion.json").read_text())
    if os.environ["GITHUB_EVENT_NAME"] == "pull_request":
        pr = event["pull_request"]
        head = oid(pr["head"]["sha"])
        current = api(f"pulls/{pr['number']}")
        newer = superseding_head(pr, current)
        if newer is not None:
            print(f"Trunk hold: {head} was superseded by {newer}, nothing to judge; "
                  "the newer head's run judges the pull request", flush=True)
            return
        require(current["head"]["sha"] == head and current["base"]["ref"] == pr["base"]["ref"],
                "pull request changed during admission")
        branch = pr["head"]["ref"]
        if branch.startswith("promote/") or branch == "trunk":
            require(pr["head"]["repo"]["full_name"] == os.environ["GH_REPO"], "foreign snapshot")
            push_proof(head, policy)
            macos_postmerge_proof(head)
        return
    group = event["merge_group"]
    sha = oid(group["head_sha"])
    base = oid(group["base_sha"])
    branch = os.environ["QUEUE_BRANCH"]
    require(branch and group["base_ref"] == "refs/heads/" + branch
            and sha == os.environ["GITHUB_SHA"] and os.environ["GITHUB_RUN_ATTEMPT"] == "1",
            "merge group does not match the qualified branch and first attempt")
    require(tip(branch) == base, "merge group base moved")
    run_id = int(os.environ["GITHUB_RUN_ID"])
    run = api(f"actions/runs/{run_id}")
    require(run["id"] == run_id, "wrong merge group run")
    paths = [".langspan/promotion.json", ".github/workflows/" + policy["workflow"], *policy["hosted_policy"]]
    for path in paths:
        git("cat-file", "-e", base + ":" + path)
    git("--literal-pathspecs", "diff", "--quiet", base, sha, "--", *paths)
    full_jobs(run, sha, "merge_group", policy)
    entry = queue_head(branch)
    pr = entry["pullRequest"]
    require(entry["baseCommit"]["oid"] == base and entry["headCommit"]["oid"] == sha,
            "queue entry differs from the checked group")
    trunk = tip("trunk")
    git("--literal-pathspecs", "diff", "--quiet", base, trunk, "--", *paths)
    if pr["headRefName"] == "trunk" or pr["headRefName"].startswith("promote/"):
        require(pr["isCrossRepository"] is False, "foreign snapshot")
        head = oid(pr["headRefOid"])
        git("merge-base", "--is-ancestor", base, head)
        git("merge-base", "--is-ancestor", head, trunk)
        if head != trunk:
            push_proof(head, policy)
        macos_postmerge_proof(head)
        require(git("rev-parse", head + "^{tree}") == git("rev-parse", sha + "^{tree}"),
                "queue tree differs from the verified snapshot")
    push_proof(trunk, policy)
    report = open_report()
    if report is not None:
        raise ValueError(f"trunk-red report {report['html_url']}")
    require(tip("trunk") == trunk and tip(branch) == base, "branch moved during verification")
    print(f"Trunk hold passed on group {sha}, base {base}, trunk {trunk}", flush=True)


def queue_head(branch):
    owner, repo = os.environ["GH_REPO"].split("/")
    query = """query($owner:String!,$repo:String!,$branch:String!){
      repository(owner:$owner,name:$repo){mergeQueue(branch:$branch){entries(first:1){
      nodes{baseCommit{oid} headCommit{oid} pullRequest{headRefName headRefOid isCrossRepository}}}}}}"""
    reply = gh("api", "graphql", "-f", "query=" + query, "-f", "owner=" + owner,
               "-f", "repo=" + repo, "-f", "branch=" + branch)
    return reply["data"]["repository"]["mergeQueue"]["entries"]["nodes"][0]


WIP_LIMIT = 5
AGENT_WIP_LIMIT = 40
AGENT_AUTHOR_WIP_LIMIT = 40
HOT_COMPONENTS = ("protocol", "briefing", "install", "cli", "graph")
RELEASE_BRANCHES = ("release-please--", "release-fixtures/", "promote/")
AGENT_BRANCHES = ("agent/", "swarm/", "langspan/wake/")


def is_release_pr(pr):
    return pr["headRefName"].startswith(RELEASE_BRANCHES)


def pr_author(pr):
    author = pr.get("author")
    if not isinstance(author, dict):
        author = pr.get("user")
    if not isinstance(author, dict):
        return "", False
    login = str(author.get("login") or "").strip().lower()
    is_bot = author.get("is_bot") is True or author.get("type") == "Bot"
    return login, is_bot


def is_agent_pr(pr):
    _, is_bot = pr_author(pr)
    return is_bot or pr["headRefName"].startswith(AGENT_BRANCHES)


def hot_components(pr):
    found = set()
    for entry in pr.get("files") or []:
        path = entry["path"]
        for name in HOT_COMPONENTS:
            if path == f"src/{name}.rs" or path.startswith(f"src/{name}/"):
                found.add(name)
    return found


def agent_limit_problems(agent_prs, actor):
    found = []
    if actor is not None:
        by_actor = sum(1 for pr in agent_prs if (pr_author(pr)[0] or "unknown") == actor)
        if by_actor > AGENT_AUTHOR_WIP_LIMIT:
            found.append(
                f"Agent per-author WIP limit: {actor} has {by_actor} agent pull requests open, "
                f"more than the limit of {AGENT_AUTHOR_WIP_LIMIT}: finish or close one first."
            )
    else:
        counts = {}
        for pr in agent_prs:
            key = pr_author(pr)[0] or "unknown"
            counts[key] = counts.get(key, 0) + 1
        for key, count in sorted(counts.items()):
            if count > AGENT_AUTHOR_WIP_LIMIT:
                found.append(
                    f"Agent per-author WIP limit: {key} has {count} agent pull requests open, "
                    f"more than the limit of {AGENT_AUTHOR_WIP_LIMIT}: finish or close one first."
                )
    if len(agent_prs) > AGENT_WIP_LIMIT:
        found.append(
            f"Agent total WIP limit: {len(agent_prs)} agent pull requests are open, "
            f"more than the limit of {AGENT_WIP_LIMIT}: finish or close one first."
        )
    return found


def wip_problems(current, prs):
    counted = [pr for pr in prs if not is_release_pr(pr)]
    agent_prs = [pr for pr in counted if is_agent_pr(pr)]
    human_prs = [pr for pr in counted if not is_agent_pr(pr)]
    mine = next((pr for pr in prs if pr["number"] == current), None)
    if mine is not None and is_release_pr(mine):
        return []
    found = []
    if mine is None:
        if len(human_prs) > WIP_LIMIT:
            found.append(
                f"Human WIP limit: {len(human_prs)} pull requests are open, more than the limit of {WIP_LIMIT} "
                "(release, promotion and agent pull requests don't count): finish or close one first."
            )
        found.extend(agent_limit_problems(agent_prs, None))
        return found
    if is_agent_pr(mine):
        actor = pr_author(mine)[0] or "unknown"
        found.extend(agent_limit_problems(agent_prs, actor))
    elif len(human_prs) > WIP_LIMIT:
        found.append(
            f"Human WIP limit: {len(human_prs)} pull requests are open, more than the limit of {WIP_LIMIT} "
            "(release, promotion and agent pull requests don't count): finish or close one first."
        )
    for name in sorted(hot_components(mine)):
        others = sorted(pr["number"] for pr in counted
                        if pr["number"] != current and name in hot_components(pr))
        if others:
            numbers = ", ".join(f"#{n}" for n in others)
            found.append(f"Hot component {name} already has an open pull request ({numbers}): "
                         f"land or close it before opening another on src/{name}.")
    return found


def wip_limit(argv):
    """The work-in-progress limit of docs/development-process.md#work-in-progress.

    At most 5 open human pull requests, at most 40 open agent pull requests
    per author and 40 in total across all agent pull requests, not counting
    release and promotion pull requests, and at most one open pull request per
    hot component of the module map (docs/architecture.md#module-map): a
    top-level module of src/, as its file src/NAME.rs and its folder src/NAME/.
    A pull request is classified as an agent pull request when its author is a
    bot account (author.is_bot or user.type == "Bot") or its headRefName starts
    with one of AGENT_BRANCHES. Reads the open pull requests as the JSON of
    `gh pr list --json number,headRefName,author,files`, from a file or `-` for
    standard input. Prints one line per broken limit and returns 1, or returns 0.
    """
    parser = argparse.ArgumentParser(prog="trunk-hold.py wip-limit",
                                     description=wip_limit.__doc__.splitlines()[0])
    parser.add_argument("--pr", type=int, required=True, help="this pull request's number")
    parser.add_argument("--open-json", required=True, help="gh pr list JSON, or - for stdin")
    args = parser.parse_args(argv)
    text = sys.stdin.read() if args.open_json == "-" else Path(args.open_json).read_text(encoding="utf-8")
    found = wip_problems(args.pr, json.loads(text))
    for line in found:
        print(line)
    return 1 if found else 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["wip-limit"]:
        sys.exit(wip_limit(sys.argv[2:]))
    check()
