"""The nightly revert and flake ledger (.github/workflows/ledger-nightly.yml).

Usage: python3 -I -B scripts/delivery_report/ledger.py --since ISO [--until ISO]
           [--rev REV] [--runs FILE] [--junit DIR] [--issues FILE] [--out FILE]

Counts, over the window, from the local clone and files the workflow fetched
with `gh` (this script makes no network call):
  landed      first-parent commits of REV (default origin/trunk) committed in the window
  reverts     commits in the window whose message says "This reverts commit SHA";
              within_7d when SHA was committed at most 7 days before its revert
  revert_rate reverts within 7 days over landed (null when nothing landed)
  fixups      owner fix-ups: commits in the window with a `Fixes-landed: SHA` trailer
              line, for a fix of a landed commit that is not a `git revert`;
              within_7d when SHA was committed at most 7 days before the fix
  flaky       tests a nextest JUnit report under DIR records as failing a try
              and then passing (<flakyFailure>, no <failure>): TRY 2 or later
  infra_reruns trunk runs in FILE (`gh api .../runs` pages) that passed on a
              later attempt of the same commit: CI or GitHub infra, never a
              revert or a code fix (plan item C)
  trunk_red   `trunk-red` issues in FILE (`gh issue list --json`) opened in the window
Prints a Markdown summary and writes the JSON to --out. Exit 0 whatever it
counts; 2 when an input can't be read. It never blocks anything.
"""

import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ElementTree

REVERTS = re.compile(r"This reverts commit ([0-9a-f]{7,40})")
FIXES_LANDED = re.compile(r"^Fixes-landed:[ \t]*([0-9a-f]{7,40})[ \t]*$", re.MULTILINE)
WEEK = 7 * 24 * 3600
MAX_REPORT_BYTES = 64 * 1024 * 1024


def when(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00")).astimezone(datetime.timezone.utc)


def git(*args):
    return subprocess.check_output(["git", *args], text=True)


def commits(rev, since, until):
    """(sha, unix time, message) of REV's first-parent commits in [since, until)."""
    raw = git("log", "--first-parent", "--format=%H%x00%ct%x00%B%x01", f"--since={since.isoformat()}",
              f"--until={until.isoformat()}", rev)
    out = []
    for record in raw.split("\x01"):
        record = record.strip("\n")
        if record:
            sha, stamp, message = record.split("\x00", 2)
            out.append((sha, int(stamp), message))
    return out


def committed_at(sha):
    try:
        return int(git("show", "-s", "--format=%ct", sha).strip())
    except subprocess.CalledProcessError:
        return None


def follow_ups(landed, pattern, field, stamp_of=committed_at):
    out = []
    for sha, stamp, message in landed:
        for target in pattern.findall(message):
            then = stamp_of(target)
            out.append({"commit": sha, field: target,
                        "within_7d": then is not None and 0 <= stamp - then <= WEEK})
    return out


def reverts(landed, stamp_of=committed_at):
    return follow_ups(landed, REVERTS, "reverted", stamp_of)


def fixups(landed, stamp_of=committed_at):
    return follow_ups(landed, FIXES_LANDED, "fixed", stamp_of)


def flaky(directory):
    """(reports read, [{"report", "test"}]) for every junit.xml under DIRECTORY."""
    reports, found = 0, []
    for root, _, files in os.walk(directory or ""):
        for name in sorted(files):
            if not name.endswith(".xml"):
                continue
            path = os.path.join(root, name)
            if os.path.getsize(path) > MAX_REPORT_BYTES:
                raise ValueError(f"{path} is over the {MAX_REPORT_BYTES}-byte bound")
            reports += 1
            for case in ElementTree.parse(path).getroot().iter("testcase"):
                if case.find("flakyFailure") is not None and case.find("failure") is None:
                    found.append({"report": os.path.relpath(path, directory),
                                  "test": f"{case.get('classname')} {case.get('name')}"})
    return reports, found


def infra_reruns(pages, since, until):
    out = []
    for page in pages:
        for run in page.get("workflow_runs", []):
            created = when(run["created_at"])
            if since <= created < until and run.get("run_attempt", 1) > 1 and run.get("conclusion") == "success":
                out.append({"run": run["id"], "sha": run["head_sha"], "passed_on_attempt": run["run_attempt"]})
    return out


def trunk_red(issues, since, until):
    return [{"number": issue["number"], "state": issue.get("state")}
            for issue in issues if since <= when(issue["createdAt"]) < until]


def ledger(since, until, landed, revert_rows, reports, flaky_rows, reruns, red, fixup_rows=()):
    within = sum(1 for row in revert_rows if row["within_7d"])
    return {
        "since": since.isoformat(), "until": until.isoformat(),
        "landed": len(landed),
        "reverts": revert_rows, "reverts_within_7d": within,
        "revert_rate": round(within / len(landed), 4) if landed else None,
        "fixups": list(fixup_rows), "fixups_within_7d": sum(1 for row in fixup_rows if row["within_7d"]),
        "junit_reports": reports, "flaky": flaky_rows,
        "infra_reruns": reruns, "trunk_red": red,
    }


def markdown(data):
    rate = "n/a" if data["revert_rate"] is None else f"{data['revert_rate']:.2%}"
    lines = [
        f"### Revert and flake ledger, {data['since']} to {data['until']}",
        "",
        "| landed | reverts within 7 days | revert rate | owner fix-ups within 7 days | flaky retries | JUnit reports "
        "| infra reruns | trunk-red opened |",
        "| --- | --- | --- | --- | --- | --- | --- | --- |",
        f"| {data['landed']} | {data['reverts_within_7d']} | {rate} | {data['fixups_within_7d']} | {len(data['flaky'])} | "
        f"{data['junit_reports']} | {len(data['infra_reruns'])} | {len(data['trunk_red'])} |",
    ]
    for row in data["reverts"]:
        lines.append(f"- revert `{row['commit'][:10]}` of `{row['reverted'][:10]}`"
                     + ("" if row["within_7d"] else " (landed over 7 days earlier, or unknown)"))
    for row in data["fixups"]:
        lines.append(f"- fix-up `{row['commit'][:10]}` of `{row['fixed'][:10]}`"
                     + ("" if row["within_7d"] else " (landed over 7 days earlier, or unknown)"))
    for row in data["flaky"]:
        lines.append(f"- flaky: `{row['test']}` ({row['report']})")
    for row in data["infra_reruns"]:
        lines.append(f"- infra: run {row['run']} passed on attempt {row['passed_on_attempt']}")
    return "\n".join(lines) + "\n"


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--since", required=True)
    parser.add_argument("--until")
    parser.add_argument("--rev", default="origin/trunk")
    parser.add_argument("--runs")
    parser.add_argument("--junit")
    parser.add_argument("--issues")
    parser.add_argument("--out")
    args = parser.parse_args(argv)
    try:
        since = when(args.since)
        until = when(args.until) if args.until else datetime.datetime.now(datetime.timezone.utc)
        landed = commits(args.rev, since, until)
        reports, flaky_rows = flaky(args.junit) if args.junit else (0, [])
        pages = json.load(open(args.runs, encoding="utf-8")) if args.runs else []
        issues = json.load(open(args.issues, encoding="utf-8")) if args.issues else []
        data = ledger(since, until, landed, reverts(landed), reports, flaky_rows,
                      infra_reruns(pages, since, until), trunk_red(issues, since, until), fixups(landed))
    except (OSError, ValueError, KeyError, ElementTree.ParseError, subprocess.CalledProcessError) as error:
        print(f"ledger: cannot read the inputs: {error}", file=sys.stderr)
        return 2
    if args.out:
        with open(args.out, "w", encoding="utf-8") as out:
            json.dump(data, out, indent=2)
            out.write("\n")
    print(markdown(data), end="")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
