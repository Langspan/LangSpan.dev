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


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def check():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    policy = json.loads((Path(os.environ["POLICY_ROOT"]) / ".langspan/promotion.json").read_text())
    if os.environ["GITHUB_EVENT_NAME"] == "pull_request":
        pr = event["pull_request"]
        head = oid(pr["head"]["sha"])
        current = api(f"pulls/{pr['number']}")
        require(current["head"]["sha"] == head and current["base"]["ref"] == pr["base"]["ref"],
                "pull request changed during admission")
        branch = pr["head"]["ref"]
        if branch.startswith("promote/") or branch == "trunk":
            require(pr["head"]["repo"]["full_name"] == os.environ["GH_REPO"], "foreign snapshot")
            push_proof(head, policy)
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
HOT_COMPONENTS = ("protocol", "briefing", "install", "cli", "graph")
RELEASE_BRANCHES = ("release-please--", "release-fixtures/", "promote/")


def hot_components(pr):
    found = set()
    for entry in pr.get("files") or []:
        path = entry["path"]
        for name in HOT_COMPONENTS:
            if path == f"src/{name}.rs" or path.startswith(f"src/{name}/"):
                found.add(name)
    return found


def wip_problems(current, prs):
    counted = [pr for pr in prs if not pr["headRefName"].startswith(RELEASE_BRANCHES)]
    found = []
    if len(counted) > WIP_LIMIT:
        found.append(f"{len(counted)} pull requests are open, more than the limit of {WIP_LIMIT} "
                     "(release and promotion pull requests don't count): finish or close one first.")
    mine = next((pr for pr in prs if pr["number"] == current), None)
    if mine is None or mine["headRefName"].startswith(RELEASE_BRANCHES):
        return found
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

    At most 5 open pull requests, not counting release and promotion ones,
    and at most one open pull request per hot component of the module map
    (docs/architecture.md#module-map): a top-level module of src/, as its
    file src/NAME.rs and its folder src/NAME/. Reads the open pull requests
    as the JSON of `gh pr list --json number,headRefName,files`, from a file
    or `-` for standard input. Prints one line per broken limit and returns
    1, or returns 0.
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
