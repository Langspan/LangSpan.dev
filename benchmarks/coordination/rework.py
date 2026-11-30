"""The rework benchmark file (issue #847): what `langspan today` reads to
estimate the rework a refusal avoided (issue #80).

    python3 rework.py RUN_DIR... --hardware TEXT --evidence PATH --output FILE

reads every trial record under the matrix directories RUN_DIR, summarizes
them with the driver's `summarize`, and writes, per host the records ran,
that host's `rework` figures for the arm with LangSpan beside its
`worktrees` arm: `avoided_per_adapted`, the refusals settled `adapted` and
the repair tokens per outcome. The file names only the hosts its records
ran, so a host it did not run gets no estimate.

The figure is a difference of group means from one repair round per trial,
as `summarize` defines it, not the effect of any one refusal. It is `null`
when the arm with LangSpan settled no refusal as `adapted`.
"""

import argparse
import json
import sys
from pathlib import Path

import driver
import matrix

HERE = Path(__file__).resolve().parent
VERSION = 1
# The real hosts a record's agent can name, as LangSpan names a session's
# host (the part of its ID before the first dot). The stand-in is no host.
HOSTS = ("claude-code",)


def load_schema():
    return json.loads((HERE / "rework.schema.json").read_text(encoding="utf-8"))


def build(records, hardware, evidence):
    """The benchmark file for RECORDS, every trial record of one family and
    session count, run on HARDWARE and retained at EVIDENCE. Raises
    ValueError when the records cover more than one family or session
    count, or hold no arm with LangSpan beside a worktrees arm."""
    conditions = {(r["family"], r["sessions"], r["stagger_s"]) for r in records}
    if len(conditions) != 1:
        raise ValueError("the records cover %d conditions (family, sessions, stagger); "
                         "give the trials of one only" % len(conditions))
    (family, sessions, stagger), = conditions
    commits = {r["versions"]["langspan_commit"] for r in records if r["arm"] in driver.LANGSPAN_ARMS}
    if len(commits) != 1:
        raise ValueError("the trials with LangSpan ran %d LangSpan commits; give the trials of one"
                         % len(commits))
    hosts = []
    for group in driver.summarize(records):
        if group["arm"] not in driver.LANGSPAN_ARMS or not group["rework"]:
            continue
        if group["rework"]["trials"]["worktrees"] == 0:
            continue
        if group["agent"] not in HOSTS:
            raise ValueError("agent %r is not a real host (%s); a dry run makes no benchmark file"
                             % (group["agent"], ", ".join(HOSTS)))
        ran = [r for r in records if r["agent"] == group["agent"] and r["arm"] == group["arm"]]
        rework = group["rework"]
        hosts.append({
            "host": group["agent"],
            "agent_cli": sorted({r["versions"]["agent_cli"] or "unknown" for r in ran}),
            "models": sorted({model for r in ran for model in r["versions"]["models"]}),
            "arm": group["arm"],
            "n": min(rework["trials"]["this_arm"], rework["trials"]["worktrees"]),
            "trials": rework["trials"],
            "adapted": rework["adapted"],
            "avoided_per_adapted": rework["avoided_per_adapted"],
            "repair_tokens_mean": rework["repair_tokens_mean"],
            "by_outcome": rework["by_outcome"],
        })
    if not hosts:
        raise ValueError("no arm with LangSpan ran beside a worktrees arm with recorded refusal outcomes")
    return {
        "version": VERSION,
        "family": family,
        "sessions": sessions,
        "stagger_s": stagger,
        "n": min(host["n"] for host in hosts),
        "hardware": hardware,
        "langspan_commit": commits.pop(),
        "evidence": evidence,
        "hosts": hosts,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("paths", nargs="+", type=Path, help="matrix directories")
    parser.add_argument("--hardware", required=True, help="the machine the trials ran on")
    parser.add_argument("--evidence", required=True, help="where the records are retained, from the repository root")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        named, missing = matrix.read_trials(args.paths)
        if missing:
            raise ValueError("%d trials have no record: %s" % (len(missing), ", ".join(map(str, missing))))
        built = build([record for _, record in named], args.hardware, args.evidence)
        driver.validate(built, load_schema(), where="benchmark file")
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(json.dumps({"error": "%s: %s" % (type(error).__name__, error)}), file=sys.stderr)
        return 2
    args.output.write_text(json.dumps(built, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"output": str(args.output), "hosts": [h["host"] for h in built["hosts"]], "n": built["n"]}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
