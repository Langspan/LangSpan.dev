import json
import subprocess
from functools import lru_cache
from urllib.parse import urlencode, quote

from timeline import jobs_at, millis, observed, promotion


@lru_cache(maxsize=None)
def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args], text=True).strip()


def ancestor(repo, older, newer):
    result = subprocess.run(["git", "-C", str(repo), "merge-base", "--is-ancestor", older, newer])
    if result.returncode > 1:
        result.check_returncode()
    return result.returncode == 0


@lru_cache(maxsize=None)
def api(repository, endpoint, paginate=False):
    args = ["gh", "api", "--method", "GET", f"repos/{repository}/{endpoint}"]
    if paginate:
        args.extend(["--paginate", "--slurp"])
    return json.loads(subprocess.check_output(args))


def runs(repository, sha, branch, event, cutoff, workflow=None):
    query = urlencode(dict(head_sha=sha, branch=branch, event=event, per_page=100))
    snapshots = []
    for page in api(repository, "actions/runs?" + query, True):
        for run in page["workflow_runs"]:
            created = millis(run.get("created_at"))
            if (created is not None and created > cutoff) or (workflow and run["path"] != workflow):
                continue
            if (run["head_sha"], run["head_branch"], run["event"]) != (sha, branch, event):
                continue
            for attempt in range(1, run["run_attempt"] + 1):
                path = f"actions/runs/{run['id']}/attempts/{attempt}"
                start = created if attempt == 1 else millis(api(repository, path)["run_started_at"])
                if start is not None and start > cutoff:
                    continue
                jobs = []
                for batch in api(repository, path + "/jobs?per_page=100", True):
                    for j in batch["jobs"]:
                        if j["head_sha"] != sha or j["run_attempt"] != attempt:
                            raise ValueError(f"unexpected SHA or attempt for job {j['id']}")
                        jobs.append(dict(name=j["name"], id=j["id"], run=run["id"], attempt=attempt,
                                         queued=millis(j["created_at"]), started=millis(j["started_at"]),
                                         finished=millis(j["completed_at"]), result=j["conclusion"]))
                jobs = jobs_at(jobs, cutoff)
                if start is None and not any(j[k] is not None for j in jobs
                                             for k in ("queued", "started", "finished")):
                    continue
                snapshots.append(dict(id=run["id"], attempt=attempt, created=created, attempt_start=start,
                                      event=event, head=sha, workflow=run["path"], jobs=jobs))
    return snapshots


def pull(repo, config, spec, pushes, cutoff):
    repository = config["repository"]
    number = spec["pr"]
    path = f"pulls/{number}"
    pr = api(repository, path)
    if pr["base"]["ref"] != config["main"]:
        raise ValueError(f"#{number} targets {pr['base']['ref']}, expected {config['main']}")
    opened, merged = millis(pr["created_at"]), observed(millis(pr["merged_at"]), cutoff)
    if opened > cutoff:
        return None
    head = git(repo, "rev-parse", "--verify", spec.get("head", pr["head"]["sha"]) + "^{commit}")
    snapshot = git(repo, "rev-parse", "--verify", spec.get("snapshot", head) + "^{commit}")
    if not ancestor(repo, snapshot, head):
        raise ValueError(f"snapshot {snapshot} is outside PR #{number}")
    proof = released = None
    if merged is not None:
        if head != pr["head"]["sha"]:
            raise ValueError(f"historical head differs from the merged head on #{number}")
        merge = pr["merge_commit_sha"]
        if ancestor(repo, head, merge):
            proof = "ancestry"
        elif git(repo, "rev-parse", head + "^{tree}") == git(repo, "rev-parse", merge + "^{tree}"):
            proof = "identical tree"
        else:
            raise ValueError(f"cannot verify delivery of #{number} from its head and merge trees")
        if tag := spec.get("release"):
            release = api(repository, "releases/tags/" + quote(tag, safe=""))
            if not ancestor(repo, merge, tag + "^{commit}"):
                raise ValueError(f"release {tag} does not contain #{number}")
            released = observed(millis(release["published_at"]), cutoff)
    workflows = runs(repository, head, pr["head"]["ref"], "pull_request", cutoff)
    jobs = [j for r in workflows for j in r["jobs"]]
    for earlier in spec.get("previous_heads", []):
        sha = git(repo, "rev-parse", "--verify", earlier + "^{commit}")
        workflows.extend(runs(repository, sha, pr["head"]["ref"], "pull_request", cutoff))
    for r in pushes:
        if r["head"] == head:
            jobs.extend(j for j in r["jobs"] if spec.get("use_push", {}).get(j["name"]) == r["id"])
    bindings = spec.get("use_push", {})
    selected = [j for j in jobs if bindings.get(j["name"], j["run"]) == j["run"]]
    reviews = [dict(id=r["id"], state=r["state"], at=millis(r["submitted_at"]), head=r["commit_id"])
               for page in api(repository, path + "/reviews?per_page=100", True) for r in page
               if r.get("submitted_at") and millis(r["submitted_at"]) <= cutoff]
    gates = spec["required"]
    approvals = {f"review {i}": next((r["at"] for r in reviews if r["id"] == i and
                 r["head"] == head and r["state"] == "APPROVED"), None)
                 for i in spec.get("required_reviews", [])}
    result = promotion(gates, selected, opened, merged, cutoff, millis(pr["closed_at"]), approvals)
    return dict(**result, pr=number, mode=spec["mode"], opened=opened, merged=merged,
                closed=observed(millis(pr["closed_at"]), cutoff), released=released, head=head,
                snapshot=snapshot, merge_oid=pr["merge_commit_sha"] if merged else None,
                release_tag=spec.get("release") if released else None, proof=proof, reviews=reviews,
                runs=workflows, required=gates)
