import argparse
import json
import subprocess
import sys
from pathlib import Path

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from hosted import ancestor, git, pull, runs
from local import follower, follower_log, read_attempts
from timeline import interval, millis, observed, summarize


def source_range(repo, base, head):
    return git(repo, "rev-list", "--reverse", "--first-parent", "--no-merges",
               f"{base}..{head}", "--").splitlines()


def summary(rows, keys):
    return {k: summarize([r.get(k) for r in rows]) for k in keys}


def landing_intervals(row):
    for key, start, end in [
            ("ready_to_queue_ms", "ready", "queued"), ("queue_to_gate_ms", "queued", "gate_start"),
            ("gate_to_push_ms", "gate_start", "push"), ("gate_result_to_push_ms", "gate_result", "push"),
            ("queue_to_turn_ms", "queued", "taken"), ("turn_to_push_ms", "taken", "push")]:
        row[key] = interval(row.get(start), row.get(end))


def source_changes(config, repo, aliases, cutoff):
    base, tip = [git(repo, "rev-parse", "--verify", config[k] + "^{commit}") for k in ("base", "head")]
    if not ancestor(repo, base, tip):
        raise ValueError("the cohort base must be an ancestor of its head")
    changes = {}
    members = source_range(repo, base, tip)
    for oid in members + list(config.get("submissions", {})):
        source = aliases.get(oid, oid)
        ready = millis(config.get("submissions", {}).get(source))
        if oid not in members and ready is not None and ready > cutoff:
            continue
        if source not in changes:
            try:
                authored = millis(git(repo, "show", "-s", "--format=%aI", source))
            except subprocess.CalledProcessError:
                authored = None
            changes[source] = dict(id=source, commits=[], authored=authored,
                                   ready=observed(ready, cutoff), attempts=[], promotions=[])
        if oid in members and oid not in changes[source]["commits"]:
            changes[source]["commits"].append(oid)
    return changes


def attach_landings(config, repo, attempts, changes, aliases, cutoff):
    for r in attempts:
        stages = config.get("stage_records", {}).get(r["id"], {})
        for k in ("ready", "queued", "gate_start"):
            if k in stages:
                if not stages.get("source"):
                    raise ValueError(f"missing stage evidence for {r['id']}")
                r[k] = observed(millis(stages[k]), cutoff)
                r["stage_source"] = stages["source"]
        landing_intervals(r)
        r["changes"] = []
        if r.get("target") and r.get("head"):
            try:
                candidates = source_range(repo, r["target"], r["head"])
            except subprocess.CalledProcessError:
                r["membership"] = "candidate or base unavailable"
                candidates = [r["head"]]
        else:
            candidates = [r.get("head")]
        for oid in candidates:
            source = aliases.get(oid, oid)
            if source not in changes or source in r["changes"]:
                continue
            r["changes"].append(source)
            change = changes[source]
            change["attempts"].append(r["id"])
            if r.get("queued") is not None and (change.get("queued") is None or r["queued"] < change["queued"]):
                change.update(queued=r["queued"], queued_attempt=r["id"], queue_to_gate_ms=r["queue_to_gate_ms"],
                              queue_to_turn_ms=r["queue_to_turn_ms"])
            if change["ready"] is None:
                change["ready"] = r.get("ready")
            if r.get("push") is not None and change.get("push") is None:
                change.update({k: r.get(k) for k in ("push", "taken", "gate_start", "gate_result",
                              "gate_execution_ms", "gate_to_push_ms", "gate_result_to_push_ms",
                              "turn_to_push_ms")}, landing=r["id"], snapshot=r["head"])


def push_runs(config, changes, cutoff):
    pushes = []
    heads = {r["snapshot"] for r in changes.values() if r.get("snapshot")}
    for change in changes.values():
        if not change.get("snapshot"):
            heads.update(change["commits"] or [change["id"]])
    for head in sorted(heads):
        pushes.extend(runs(config["repository"], head, config["trunk"], "push", cutoff, config["workflow"]))
    for change in changes.values():
        if change.get("push") is None:
            exact = [r for r in pushes if r["head"] in (change["commits"] or [change["id"]]) and
                     r["attempt"] == 1 and r["created"] is not None]
            if exact:
                first = min(exact, key=lambda r: r["created"])
                change.update(push=first["created"], snapshot=first["head"], push_run=first["id"])
    return pushes


def verification_runs(config, pushes, promotions, landings):
    receipts = {}
    for landing in landings:
        if landing.get("receipt"):
            receipts.setdefault(landing["head"], []).append(landing["push"])
    verifiers = {(r["id"], r["attempt"]): r for r in pushes}
    for p in promotions:
        for run in p["runs"]:
            if run["workflow"] == config["workflow"]:
                verifiers[run["id"], run["attempt"]] = run
    for run in verifiers.values():
        check = next((j for j in run["jobs"] if j["name"] == config["verifier"]), {})
        times = receipts.get(run["head"], [])
        run.update(push_to_dispatch_ms=interval(times[0] if len(times) == 1 else None, run["created"]),
                   workflow_creation_to_verdict_ms=interval(run["created"], check.get("finished")),
                   verified=check.get("finished") if check.get("result") == "success" else None,
                   verdict=check.get("result", "unknown"))
    return list(verifiers.values())


def first_verifier(verifiers, snapshot):
    matching = [r for r in verifiers if r["head"] == snapshot]
    if len({r["id"] for r in matching}) > 1 and any(r["created"] is None for r in matching):
        return None
    return min(matching, key=lambda r: (r["created"], r["attempt"]), default=None)


def collect(config, repo, state, journal, logs):
    cutoff, since = millis(config["cutoff"]), millis(config["since"])
    if since > cutoff:
        raise ValueError("since must precede cutoff")
    attempts, aliases = read_attempts(state, config["workspace"], config["trunk"], since, cutoff, logs)
    changes = source_changes(config, repo, aliases, cutoff)
    attach_landings(config, repo, attempts, changes, aliases, cutoff)
    pushes = push_runs(config, changes, cutoff)
    promotions = [p for spec in config["promotions"]
                  if (p := pull(repo, config, spec, pushes, cutoff)) is not None]
    promotions.sort(key=lambda p: p["opened"])
    verifiers = verification_runs(config, pushes, promotions, attempts)
    followers = follower(journal, cutoff)
    for p in promotions:
        paths = [journal / "follow.log"]
        if logs:
            paths.extend(logs / f for f in config.get("follower_logs", []))
        p["undated_log"] = follower_log(paths, p["pr"], p["head"])
        p["follower"] = [r["id"] for r in followers if any(
            d.get("candidate") in (p["snapshot"], p["head"]) or any(
                e.get("promotion") == p["pr"] for e in d.get("evidence", [])) for d in r["decisions"])]
    for change in changes.values():
        change["ready_to_queue_ms"] = interval(change["ready"], change.get("queued"))
        change["follower_runs"] = [r["id"] for r in followers if any(
            d.get("candidate") == change.get("snapshot") and d.get("candidate")
            for d in r["decisions"])]
        first = first_verifier(verifiers, change.get("snapshot"))
        change["push_to_dispatch_ms"] = None
        if first:
            change.update(workflow_creation_to_verdict_ms=first["workflow_creation_to_verdict_ms"],
                          verification_run=first["id"], verified=first["verified"], verdict=first["verdict"])
            if change.get("landing"):
                change["push_to_dispatch_ms"] = interval(change["push"], first["created"])
        prs = [p for p in promotions if any(ancestor(repo, oid, p["snapshot"])
               for oid in (change["commits"] or [change["id"]]))]
        change["promotions"] = [p["pr"] for p in prs]
        completed = [p for p in prs if p["merged"] is not None]
        delivery = min(completed, key=lambda p: p["merged"]) if completed else (prs[-1] if prs else None)
        if delivery:
            change.update({k: delivery[k] for k in ("mode", "eligible", "last_requirement", "merged",
                          "released", "green_to_merge_ms", "green_wait_observed_ms", "promotion_ms", "pr")})
            passing = [r["verified"] for r in pushes if r["head"] == delivery["snapshot"] and
                       r["verified"] is not None and delivery["merged"] is not None and
                       r["verified"] <= delivery["merged"]]
            change["delivery_verified_to_main_ms"] = interval(max(passing, default=None), delivery["merged"])
        else:
            change["last_requirement"] = ([config["verifier"]] if change.get("verdict") == "failure"
                                          else None)
        change["author_to_main_ms"] = interval(change["authored"], change.get("merged"))
        change["verified_to_main_ms"] = interval(change.get("verified"), change.get("merged"))
        change["observed_since_verification_ms"] = interval(change.get("verified"), change.get("merged") or cutoff)
    landing_keys = ("ready_to_queue_ms", "queue_to_gate_ms", "gate_to_push_ms",
                    "gate_execution_ms", "gate_result_to_push_ms", "queue_to_turn_ms", "turn_to_push_ms")
    verifier_keys = ("push_to_dispatch_ms", "workflow_creation_to_verdict_ms")
    rows = list(changes.values())
    return dict(cohort=config, changes=rows, landing_attempts=attempts, verification_attempts=verifiers,
                promotions=promotions, follower_runs=followers,
                outstanding=sum(r.get("merged") is None for r in rows),
                by_change=summary(rows, (*landing_keys, *verifier_keys, "verified_to_main_ms",
                                         "delivery_verified_to_main_ms", "promotion_ms", "green_to_merge_ms", "author_to_main_ms")),
                by_landing_attempt=summary(attempts, landing_keys),
                by_verification_attempt=summary(verifiers, verifier_keys),
                by_promotion_attempt=summary(promotions, ["promotion_ms", "green_to_merge_ms"]))


def main():
    parser = argparse.ArgumentParser(description="Trace observed delivery stages through a UTC cutoff.")
    parser.add_argument("cohort", type=argparse.FileType("r"), help="cohort JSON, or - for stdin")
    parser.add_argument("--repo", type=Path, default=Path.cwd(), help="local Git repository")
    parser.add_argument("--state-dir", type=Path, required=True, help="LangSpan state containing state.sqlite3")
    parser.add_argument("--follower-dir", type=Path, required=True, help="directory containing state.json and runs/")
    parser.add_argument("--logs", type=Path, help="retained copies of gate-*.log")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    report = collect(json.load(args.cohort), args.repo, args.state_dir, args.follower_dir, args.logs)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        from render import markdown
        print(markdown(report))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Delivery report failed: {error}")
