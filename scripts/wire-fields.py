#!/usr/bin/env python3
"""Write the field names a published release can read (issue #412).

Usage: python3 -I -B scripts/wire-fields.py VERSION

Reads the Rust sources at the tag vVERSION with `git show` (the checkout is
never touched), or at the commit RELEASE_REF names when it is set (HEAD on the
release pull request, before the tag exists; ADR 0058), and writes fixtures/wire-fields/VERSION.txt: every name that
the release's source files that derive `Deserialize` declare as a field (`name:` at the start of a line,
which covers struct fields and struct variants) or as a serde rename, and each `outcome:TYPE` the release's `Outcome`
enum has, one per line, sorted. The list over-approximates, because a function parameter
looks like a field, so it can only let an unknown field pass, never fail a
known one. tests/protocol.rs checks that nothing sent to a release holds a
name outside its list. Lists are frozen: an existing one is never replaced.
"""
import os
import re
import subprocess
import sys

FIELD = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?([a-z][a-z0-9_]*)\s*:(?!:)", re.M)
RENAME = re.compile(r'rename\s*=\s*"([^"]+)"')
ALIAS = re.compile(r'alias\s*=\s*"([^"]+)"')


def git(*args):
    return subprocess.run(
        ["git", "--no-optional-locks", *args],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


def outcome_types(text):
    """The wire `type` of each variant of `pub enum Outcome`, when `text` has it."""
    lines = text.splitlines()
    start = next((i for i, line in enumerate(lines) if line == "pub enum Outcome {"), None)
    if start is None:
        return set()
    found = set()
    for line in lines[start + 1 :]:
        if line == "}":
            break
        match = re.match(r"    ([A-Z][A-Za-z0-9]*)\b", line)
        if match:
            found.add(re.sub(r"(?<!^)(?=[A-Z])", "_", match.group(1)).lower())
    return found


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    version = sys.argv[1]
    tag = os.environ.get("RELEASE_REF") or f"v{version}"
    files = [
        name
        for name in git("ls-tree", "-r", "--name-only", tag).splitlines()
        if name.endswith(".rs")
        and (name.startswith("src/") or "/src/" in name)
        and "/tests/" not in name
    ]
    names = set()
    used = 0
    outcomes = set()
    for name in files:
        text = git("show", f"{tag}:{name}")
        if "Deserialize" not in text:
            continue
        used += 1
        outcomes.update(f"outcome:{kind}" for kind in outcome_types(text))
        names.update(FIELD.findall(text))
        names.update(RENAME.findall(text))
        names.update(ALIAS.findall(text))
    if not outcomes:
        sys.exit(f"no Outcome enum found at {tag}")
    names.update(outcomes)
    if not names:
        sys.exit(f"no fields found at {tag}")
    with open(f"fixtures/wire-fields/{version}.txt", "x") as out:
        out.write("".join(f"{name}\n" for name in sorted(names)))
    print(f"wrote fixtures/wire-fields/{version}.txt: {len(names)} names from {used} files")


main()
