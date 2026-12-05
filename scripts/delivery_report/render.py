from datetime import datetime, timezone


def stamp(ms):
    if ms is None:
        return "unknown"
    return datetime.fromtimestamp(ms / 1000, timezone.utc).isoformat(
        timespec="milliseconds").replace("+00:00", "Z")


def elapsed(ms):
    if ms is None:
        return "unknown"
    seconds, remainder = divmod(round(ms), 1000)
    minutes, seconds = divmod(seconds, 60)
    hours, minutes = divmod(minutes, 60)
    return f"{hours}:{minutes:02}:{seconds:02}" + (f".{remainder:03}" if remainder else "")


def cell(value):
    if value is None:
        return "unknown"
    return str(value).replace("|", "\\|").replace("\n", " ")


def table(headers, rows):
    return ["| " + " | ".join(map(cell, row)) + " |" for row in
            [headers, ["---"] * len(headers), *rows]]


def section(title, headers, rows):
    return ["", "<details>", f"<summary>{title}</summary>", "", *table(headers, rows), "", "</details>"]


def markdown(report):
    cfg = report["cohort"]
    changes = report["changes"]
    lines = [f"## {cfg['base']} through {cfg['head']}", "",
             f"At {cfg['cutoff']}, {len(changes) - report['outstanding']} of {len(changes)} "
             f"source identities had reached {cfg['main']}. {report['outstanding']} remained outstanding.",
             "", "Each median shows known and unknown counts. Durations use hours:minutes:seconds.", ""]
    attempts = {**report["by_landing_attempt"], **report["by_verification_attempt"],
                **report["by_promotion_attempt"]}
    labels = {"push_to_dispatch_ms": "confirmed push to workflow creation",
              "workflow_creation_to_verdict_ms": f"workflow creation to {cfg['verifier']} verdict (includes failures)"}

    def sample(stats):
        return f"{elapsed(stats['median_ms'])} ({stats['known']} known, {stats['unknown']} unknown)"

    lines.extend(table(["Interval", "Per change", "Per attempt"], [
        [labels.get(k, k.removesuffix("_ms").replace("_", " ")), sample(s), sample(attempts[k]) if k in attempts else "—"]
        for k, s in report["by_change"].items()]))
    lines += ["", "### Promotion attempts", ""]
    lines.extend(table(["PR", "Outcome", "Execution mode", "Eligibility UTC", "Last requirement", "Exclusive tail",
                        "Green to merge", "Merge UTC", "Release UTC", "Delivery proof"], [
        [f"[#{p['pr']}](https://github.com/{cfg['repository']}/pull/{p['pr']})",
         "merged" if p["merged"] else ("closed unmerged" if p["closed"] else "open"), p["mode"],
         stamp(p["eligible"]), ", ".join(p["last_requirement"]) or "unknown", elapsed(p["exclusive_ms"]),
         elapsed(p["green_to_merge_ms"]), stamp(p["merged"]), stamp(p["released"]), p["proof"]]
        for p in report["promotions"]]))
    for p in report["promotions"]:
        lines += ["", f"**#{p['pr']}** opened {stamp(p['opened'])}. "
                  f"Head `{p['head']}`. Merge `{p['merge_oid'] or 'unknown'}`. "
                  f"Release {p['release_tag'] or 'unknown'}. "
                  f"Observed green wait through merge, closure or cutoff was {elapsed(p['green_wait_observed_ms'])}."]
        for review in p["reviews"]:
            lines.append(f"Review {review['id']} recorded {review['state']} at {stamp(review['at'])}.")
        entries = [f"Undated follower log `{log['log']}` recorded "
                   + cell(log.get("message") or log.get("result") or log.get("stopped"))
                   for log in p["undated_log"]]
        lines.extend(dict.fromkeys(entries))
    lines += section("Source identities and their delivery stages (UTC)",
        ["Source", "Author", "Ready", "Snapshot", "First observed push", "Push to dispatch", "Verification run", "Verified",
         "Since verification through merge or cutoff", "PR attempts",
         "Eligible", "Last requirement", "Main", "Released"], [
        [c["id"], stamp(c["authored"]), stamp(c["ready"]), (c.get("snapshot") or "unknown")[:12],
         stamp(c.get("push")), elapsed(c["push_to_dispatch_ms"]), c.get("verification_run"), stamp(c.get("verified")),
         elapsed(c["observed_since_verification_ms"]), ", ".join(map(str, c["promotions"])) or "none",
         stamp(c.get("eligible")), ", ".join(c.get("last_requirement") or []) or "unknown",
         stamp(c.get("merged")) if c.get("merged") else "outstanding", stamp(c.get("released"))] for c in changes])
    lines += section("Landing attempts and native records (UTC)",
        ["Attempt", "Candidate", "Result", "Queued", "Turn", "Gate start", "Gate runtime",
         "Gate result recorded", "Confirmed push", "Gate record or log", "Cohort identities"], [
        [r["id"], r.get("head"), r["result"], stamp(r.get("queued")), stamp(r.get("taken")),
         stamp(r.get("gate_start")), elapsed(r.get("gate_execution_ms")), stamp(r.get("gate_result")),
         stamp(r.get("push")), " ".join(filter(None, [r.get("check", {}).get("check_id"),
             r.get("gate_log"), *r.get("log_copies", [])])) or "unknown",
         ", ".join(s[:8] for s in r["changes"]) or "unattributed"] for r in report["landing_attempts"]])
    lines += section("Verification workflow attempts, including failures",
        ["Candidate", "Event", "Run", "Attempt", "Workflow created UTC", "Created or restarted UTC",
         "Confirmed push to workflow creation", "Verdict", "Workflow creation to verdict"], [
        [r["head"][:12], r["event"], r["id"], r["attempt"], stamp(r["created"]), stamp(r["attempt_start"]),
         elapsed(r["push_to_dispatch_ms"]), r["verdict"], elapsed(r["workflow_creation_to_verdict_ms"])]
        for r in report["verification_attempts"]])
    checks = {}
    for p in report["promotions"]:
        for j in p["jobs"]:
            if j["name"] in p["required"]:
                checks[j["id"]] = j
    for r in report["verification_attempts"]:
        for j in r["jobs"]:
            if j["name"] == cfg["verifier"]:
                checks[j["id"]] = j
    lines += section("Required checks and verifier jobs (UTC)",
        ["Check", "Run / attempt", "Job", "Queued", "Started", "Finished", "Runner wait", "Execution", "Result"], [
        [j["name"], f"{j['run']} / {j['attempt']}", j["id"], stamp(j["queued"]), stamp(j["started"]),
         stamp(j["finished"]), elapsed(j["runner_wait_ms"]), elapsed(j["execution_ms"]), j["result"]]
        for j in checks.values()])
    lines += section("Follower decisions retained by cutoff",
        ["Run", "Candidate", "Decision UTC", "State", "Reason"], [
        [r["id"], d.get("candidate"), stamp(d["at_ms"]), d["state"], d.get("reason")]
        for r in report["follower_runs"] for d in r["decisions"]])
    return "\n".join(lines)
