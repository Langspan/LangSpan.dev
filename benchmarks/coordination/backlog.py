"""Score a long run on one backlog (issue #879) from the integration remote.

Whatever arm produced the run, the bare remote's `main` is the record: each
push that updated it (its reflog), the commits that push brought, and whether
the tests passed where it left `main`. This is the same for plain Git and
LangSpan, so the two compare on one footing.

    python3 backlog.py ORIGIN.git [--test "python3 -m unittest discover -s tests"]

A landing is verified when the tests pass on the tree it left `main` at, and
a breakage when they fail there: `main` was broken, even if a later landing
repaired it. Its commits are every non-merge commit it brought, so a merge
whose first parent is the pusher's own commit still counts the pusher's
work and not the peers' it merged.
"""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

import shared_checkout as shared

TEST_COMMAND = shared.TEST_COMMAND
TEST_SECONDS = 600


def passes(origin, sha, command, seconds):
    """Whether COMMAND succeeds on the tree of SHA, exported fresh."""
    with tempfile.TemporaryDirectory() as tree:
        archive = subprocess.run(["git", "archive", sha], cwd=origin, capture_output=True, check=True,
                                 timeout=shared.GIT_SECONDS).stdout
        subprocess.run(["tar", "-x", "-C", tree], input=archive, check=True, timeout=shared.GIT_SECONDS)
        try:
            return subprocess.run(command, shell=True, cwd=tree, capture_output=True, timeout=seconds,
                                  env={"PATH": "/usr/bin:/bin:/usr/local/bin", "PYTHONDONTWRITEBYTECODE": "1"}
                                  ).returncode == 0
        except subprocess.TimeoutExpired:
            return False


def score(origin, command=TEST_COMMAND, seconds=TEST_SECONDS):
    """Per landing on `main`: where it left `main`, when, the commits it
    brought and whether the tests passed there; and the totals, with the
    verified landings' commits per hour over the span between the first and
    last landing (none for fewer than two landings)."""
    origin = Path(origin)
    rows = [{"head": new, "at": at,
             "commits": shared.git(origin, "rev-list", "--no-merges", "--reverse", old + ".." + new).stdout.split(),
             "verified": passes(origin, new, command, seconds)}
            for old, new, at in shared.landings(origin)]
    verified = sum(len(row["commits"]) for row in rows if row["verified"])
    span = rows[-1]["at"] - rows[0]["at"] if len(rows) > 1 else 0
    return {"landed": rows, "verified_commits": verified, "breakages": sum(not row["verified"] for row in rows),
            "verified_per_hour": verified * 3600 / span if span else None}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("origin")
    parser.add_argument("--test", default=TEST_COMMAND)
    args = parser.parse_args(argv)
    json.dump(score(args.origin, args.test), sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
