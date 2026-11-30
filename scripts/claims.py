#!/usr/bin/env python3
"""Hold the README's figures to the retained evidence (issue #885).

    python3 -I -B scripts/claims.py [ROOT]

docs/claims.json lists each claim: the phrases the README states, the
benchmark record (the results.md `matrix.py report` wrote), the report
command that wrote it, and the figures to recompute from the record's
Conditions table. This exits 1 when

- a phrase is missing from the README,
- the record's own README doesn't give the claim's report command,
- a recomputed figure differs from the claim, or
- the README states a figure ("N of M", "X times", "X to Y times",
  "N trials", "N sessions") that no claim covers.

Standard library only. Exit 0 held, 1 not, 2 a claim or record that can't
be read.
"""
import json
import os
import re
import sys

FIGURE = re.compile(
    r"\b\d+ of \d+\b|\b\d+(?:\.\d+)?(?: to \d+(?:\.\d+)?)? times\b|\b\d+ (?:trials|sessions)\b"
)


def conditions(text):
    """(family, N, arm) -> {column: cell} from the record's Conditions table."""
    table = text.split("\n## Conditions\n", 1)[1].split("\n## ", 1)[0]
    lines = [line.strip().strip("|").split("|") for line in table.splitlines() if line.startswith("|")]
    head = [c.strip() for c in lines[0]]
    rows = (dict(zip(head, (c.strip() for c in cells))) for cells in lines[2:])
    return {(r["Family"], int(r["N"]), r["Arm"]): r for r in rows}


def tokens(cell):
    """One count, or "input / cache read / cache write / output" summed."""
    return sum(int(n) for n in cell.split(" / "))


def check(claim, rows):
    name, family = claim["id"], claim["family"]
    for want in claim.get("passed", ()):
        got = rows[(family, want["n"], want["arm"])]["Combined build passed"].split(" (")[0]
        if got != want["value"]:
            yield f'{name}: {want["arm"]} at N = {want["n"]} passed {got}, not {want["value"]}'
    for want in claim.get("ratios", ()):
        column = want["column"]
        got = [tokens(rows[(family, n, want["arm"])][column]) / tokens(rows[(family, n, want["over"])][column])
               for n in want["n"]]
        got = (round(min(got), 2), round(max(got), 2))
        if got != (want["low"], want["high"]):
            yield f'{name}: {column} of {want["arm"]} over {want["over"]} is {got[0]} to {got[1]} times, not {want["low"]} to {want["high"]}'
    if "trials" in claim:
        got = sum(int(r["Trials"]) for r in rows.values())
        if got != claim["trials"]:
            yield f'{name}: the record has {got} trials, not {claim["trials"]}'


def read(root, path):
    with open(os.path.join(root, path), encoding="utf-8") as f:
        return f.read()


def problems(root):
    claims = json.loads(read(root, "docs/claims.json"))
    readme = read(root, "README.md")
    for claim in claims:
        for phrase in claim["text"]:
            if phrase not in readme:
                yield f'{claim["id"]}: README does not say "{phrase}"'
            readme = readme.replace(phrase, " ")
        if claim["reproduce"] not in read(root, os.path.join(os.path.dirname(claim["evidence"]), "README.md")):
            yield f'{claim["id"]}: the record\'s README does not give "{claim["reproduce"]}"'
        yield from check(claim, conditions(read(root, claim["evidence"])))
    for line in readme.splitlines():
        if "img.shields.io" not in line:
            for figure in FIGURE.findall(line):
                yield f'README states "{figure}" with no claim in docs/claims.json'


def main():
    root = sys.argv[1] if len(sys.argv) > 1 else "."
    try:
        found = list(problems(root))
    except (OSError, KeyError, IndexError, ValueError) as e:
        print(f"claims: cannot read a claim or its record ({type(e).__name__}: {e}); "
              "fix docs/claims.json or restore the record", file=sys.stderr)
        return 2
    for p in found:
        print(f"claims: {p}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
