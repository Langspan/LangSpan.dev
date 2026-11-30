"""Score a long run on one backlog (issue #879) from the integration remote.

Whatever arm produced the run, the bare remote's `main` is the record: every
commit that reached it, when (its reflog), and whether the tests passed on
that commit. This is the same for plain Git and LangSpan, so the two compare
on one footing.

    python3 backlog.py ORIGIN.git [--test "python3 -m unittest discover -s tests"]

A commit is verified when the tests pass on its tree, and a breakage when
they fail there: it reached `main` broken, even if a later commit repaired it.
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


def commits(origin):
    """The commits `main` gained, oldest first, without the starting one."""
    out = shared.git(origin, "rev-list", "--first-parent", "--reverse", "main").stdout.split()
    return out[1:]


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
    """Per commit that reached `main`: its time and whether the tests passed;
    and the totals, with changes shipped per hour over the span between the
    first and last landing (none for fewer than two landings)."""
    origin = Path(origin)
    shas = commits(origin)
    times = shared.landing_times(origin)[-len(shas):] if shas else []
    rows = [{"commit": sha, "at": at, "verified": passes(origin, sha, command, seconds)}
            for sha, at in zip(shas, times)]
    verified = sum(row["verified"] for row in rows)
    span = rows[-1]["at"] - rows[0]["at"] if len(rows) > 1 else 0
    return {"landed": rows, "verified": verified, "breakages": len(rows) - verified,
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
