"""Fail when a test left a `langspan promote --follow` running under DIR.

Usage: python3 -I -B scripts/stray-followers.py DIR

DIR is the temporary directory the test suite ran in (its TMPDIR). Run it
after the suite: every follower a test started has a state directory under
DIR, and one still running outlived its test.
"""

import os
import subprocess
import sys


def strays(root, listing):
    prefix = os.path.join(os.path.realpath(root), "")
    found = []
    for line in listing.splitlines():
        pid, _, command = line.strip().partition(" ")
        words = command.split()
        if not words or os.path.basename(words[0]) != "langspan":
            continue
        if "promote" not in words or "--follow" not in words:
            continue
        for index, word in enumerate(words[:-1]):
            if word == "--state-dir" and os.path.realpath(words[index + 1]).startswith(prefix):
                found.append((pid, command))
                break
    return found


def main(argv):
    if len(argv) != 2 or not os.path.isdir(argv[1]):
        print("usage: python3 -I -B scripts/stray-followers.py DIR", file=sys.stderr)
        return 2
    listing = subprocess.run(
        ["ps", "-axww", "-o", "pid=,command="],
        check=True,
        capture_output=True,
    ).stdout.decode(errors="replace")
    found = strays(argv[1], listing)
    for pid, command in found:
        print(f"stray follower {pid}: {command}")
    if found:
        print(
            f"{len(found)} promotion follower(s) under {argv[1]} outlived their tests",
            file=sys.stderr,
        )
        return 1
    print(f"no promotion follower under {argv[1]} outlived its test")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
