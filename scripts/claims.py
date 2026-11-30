#!/usr/bin/env python3
"""Hold the README's figures to the retained evidence (issue #885).

    python3 -I -B scripts/claims.py [ROOT]

docs/claims.json lists each claim: the phrases the README states, the
evidence record and the figures to recompute from it. This exits 1 when

- a phrase is missing from the README,
- a recomputed figure differs from the claim, or
- the README states a figure ("N of M", "X to Y times") outside every claim.

A K1 evidence record lists each trial as a row of results.md and each arm as a
row of the evidence README's summary table; both are read here, so a figure
changes only when its record does. Standard library only. Exit 0 held, 1 not,
2 a claim or record that can't be read.
"""
import json
import os
import re
import sys

FIGURE = re.compile(r"\b\d+ of \d+\b|\b\d+(?:\.\d+)? to \d+(?:\.\d+)? times\b")
TRIAL = re.compile(r"^\| \w+-n(\d+)-s\d+-(\w+) \|")
SUMMARY = re.compile(r"^\| (\d+) \| `(\w+)` \|")
TOKENS_COLUMN = 8


def passes(text):
    """(sessions, arm) -> (passed, trials) from the per-trial rows of results.md."""
    counts = {}
    for line in text.splitlines():
        m = TRIAL.match(line)
        if m:
            passed, total = counts.get((int(m[1]), m[2]), (0, 0))
            built = line.split("|")[4].strip() == "passed"
            counts[(int(m[1]), m[2])] = (passed + built, total + 1)
    return counts


def tokens(text):
    """(sessions, arm) -> tokens per trial from the evidence README's summary table."""
    per_trial = {}
    for line in text.splitlines():
        m = SUMMARY.match(line)
        if m:
            per_trial[(int(m[1]), m[2])] = int(line.split("|")[TOKENS_COLUMN].replace(",", ""))
    return per_trial


def check_passes(claim, text):
    counts = passes(text)
    for want in claim["passed"]:
        got = counts.get((want["sessions"], want["arm"]))
        if got != (want["passed"], want["of"]):
            yield f'{claim["id"]}: {want["arm"]} at {want["sessions"]} sessions is {got}, not {want["passed"]} of {want["of"]}'


def check_ratios(claim, text):
    per_trial = tokens(text)
    for want in claim["ratios"]:
        ratios = [per_trial[(n, "langspan")] / per_trial[(n, want["over"])] for n in (2, 5)]
        got = (round(min(ratios), 2), round(max(ratios), 2))
        if got != (want["low"], want["high"]):
            yield f'{claim["id"]}: tokens over {want["over"]} are {got[0]} to {got[1]} times, not {want["low"]} to {want["high"]}'


def problems(root):
    with open(os.path.join(root, "docs/claims.json"), encoding="utf-8") as f:
        claims = json.load(f)
    with open(os.path.join(root, "README.md"), encoding="utf-8") as f:
        readme = f.read()
    for claim in claims:
        with open(os.path.join(root, claim["evidence"]), encoding="utf-8") as f:
            evidence = f.read()
        for phrase in claim["text"]:
            if phrase not in readme:
                yield f'{claim["id"]}: README does not say "{phrase}"'
            readme = readme.replace(phrase, " ")
        yield from check_passes(claim, evidence) if "passed" in claim else ()
        yield from check_ratios(claim, evidence) if "ratios" in claim else ()
    for line in readme.splitlines():
        if "img.shields.io" not in line:
            for figure in FIGURE.findall(line):
                yield f'README states "{figure}" with no claim in docs/claims.json'


def main():
    root = sys.argv[1] if len(sys.argv) > 1 else "."
    try:
        found = list(problems(root))
    except (OSError, KeyError, ValueError) as e:
        print(f"claims: cannot read a claim or its record: {e}", file=sys.stderr)
        return 2
    for p in found:
        print(f"claims: {p}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
