"""Fail when a test left a `langspan promote --follow` running under DIR.

Usage: python3 -I -B scripts/stray-followers.py [--record FILE | --baseline FILE] DIR...

A follower counts when its --state-dir is under a DIR and it is orphaned
(parent pid 1): the process that started it has exited. --record FILE, run
before the tests, writes the pids of the followers already under the DIRs;
--baseline FILE, run after them, leaves those out, so only followers that
appeared during the tests are reported.
"""

import argparse
import os
import subprocess
import sys

USAGE = "usage: python3 -I -B scripts/stray-followers.py [--record FILE | --baseline FILE] DIR..."


def followers(root, listing):
    prefix = os.path.join(os.path.realpath(root), "")
    found = []
    for line in listing.splitlines():
        pid, _, rest = line.strip().partition(" ")
        ppid, _, command = rest.strip().partition(" ")
        words = command.split()
        if not words or os.path.basename(words[0]) != "langspan":
            continue
        if "promote" not in words or "--follow" not in words:
            continue
        for index, word in enumerate(words[:-1]):
            if word == "--state-dir" and os.path.realpath(words[index + 1]).startswith(prefix):
                found.append((pid, ppid, command))
                break
    return found


def strays(root, listing, baseline=frozenset()):
    return [(pid, command) for pid, ppid, command in followers(root, listing)
            if ppid == "1" and pid not in baseline]


def listing():
    return subprocess.run(
        ["ps", "-axww", "-o", "pid=,ppid=,command="],
        check=True,
        capture_output=True,
    ).stdout.decode(errors="replace")


def main(argv):
    parser = argparse.ArgumentParser(add_help=False)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--record")
    mode.add_argument("--baseline")
    parser.add_argument("dirs", nargs="*")
    args, unknown = parser.parse_known_args(argv[1:])
    if unknown or not args.dirs or not all(os.path.isdir(d) for d in args.dirs):
        print(USAGE, file=sys.stderr)
        return 2
    processes = listing()
    if args.record:
        pids = sorted({pid for d in args.dirs for pid, _, _ in followers(d, processes)})
        with open(args.record, "w", encoding="utf-8") as out:
            out.write("".join(f"{pid}\n" for pid in pids))
        print(f"{len(pids)} promotion follower(s) already running under {' '.join(args.dirs)}")
        return 0
    baseline = frozenset()
    if args.baseline:
        with open(args.baseline, encoding="utf-8") as recorded:
            baseline = frozenset(recorded.read().split())
    found = {pid: command for d in args.dirs for pid, command in strays(d, processes, baseline)}
    for pid, command in found.items():
        print(f"stray follower {pid}: {command}")
    if found:
        print(
            f"{len(found)} orphaned promotion follower(s) under {' '.join(args.dirs)} outlived their tests",
            file=sys.stderr,
        )
        return 1
    print(f"no promotion follower under {' '.join(args.dirs)} outlived its test")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
