#!/usr/bin/env python3
"""Check LangSpan's engineering knowledge and write its coverage matrix.

The catalog (docs/engineering/catalog.md) names every principle once, with a
stable ID, the page that defines it and its source. This script checks that:

- every ID is well formed and unique, and every name is unique;
- each principle's name is defined, as a table row or a bold name, in the
  page the catalog says defines it, and the linked heading exists there;
- each principle has a good and a bad example in docs/engineering/examples.md;
- each source ID is in the source registry (docs/engineering/sources.md);
- every skill in .agents/skills/ is in the catalog, and the reverse;
- each skill's frontmatter meets the Agent Skills specification, with a
  description that YAML reads as written, its body
  has the required sections and stays within the size limits, and Claude
  Code's link to it resolves;
- every ID a skill or an evaluation case names is in the catalog, every skill
  an evaluation or the routing table names exists, and every principle is
  carried by at least one skill;
- every principle ID in REQUIRED below is still in the catalog, so none
  disappears silently. A retired principle stays, marked "Superseded by".

It then writes docs/engineering/coverage.md from those sources. With
--check it fails instead when the file is out of date.

Usage: knowledge-check.py [--check] [ROOT]
"""

import json
import os
import re
import sys

CATALOG = "docs/engineering/catalog.md"
SOURCES = "docs/engineering/sources.md"
COVERAGE = "docs/engineering/coverage.md"
SKILLS = ".agents/skills"
CLAUDE_SKILLS = ".claude/skills"
CASES = "benchmarks/skills/cases.json"
EXAMPLES = "docs/engineering/examples.md"
SECTIONS = ["## Load", "## Protect first", "## Method", "## Tools", "## Examples",
            "## Evidence and acceptance", "## Continue, stop or escalate", "## Failure modes"]

REQUIRED = """
    UX-001 UX-002 UX-003 UX-004 UX-005 UX-006 UX-007 UX-008 SYS-001 SYS-002
    SYS-003 VER-001 EXE-001 EXE-002 EXE-003 EXE-004 EXE-005 EXE-006 EXE-007 EXE-008
    EXE-009 EXE-010 EXE-011 EXE-012 EXE-013 VER-002 VER-003 VER-004 VER-005 VER-006
    VER-007 VER-008 VER-009 VER-010 VER-011 VER-012 DES-001 DES-002 DES-003 DES-004
    DES-005 DES-006 DES-007 DES-008 DES-009 DES-010 DES-011 DES-012 DES-013 DES-014
    DES-015 DES-016 DES-017 DES-018 DES-019 DES-020 REV-001 REV-002 REV-003 REV-004
    REV-005 REV-006 REV-007 REV-008 REV-009 REV-010 TUI-001 TUI-002 TUI-003 TUI-004
    TUI-005 TUI-006 STO-001 PAR-001 PAR-002 PAR-003 PAR-004 PAR-005 PAR-006 PAR-007
    PAR-008 PAR-009 PAR-010 PAR-011 PAR-012 PAR-013 PAR-014 PAR-015 PAR-016 ORG-001
    ORG-002 ORG-003 ORG-004 ORG-005 ORG-006 ORG-007 ORG-008 ORG-009 ORG-010 ORG-011
    ORG-012 ORG-013 ORG-014 ORG-015 ORG-016
""".split()
PLAYBOOKS = [
    "PB-PERF", "PB-SIMPLIFY", "PB-REGRESS", "PB-CONCUR", "PB-EQUIV",
    "PB-ASSURE", "PB-DELIVERY", "PB-TUI", "PB-UX", "PB-WEB", "PB-STORY",
    "PB-VALUE", "PB-SCALE",
]

ID = re.compile(r"\b([A-Z]{2,3}-\d{3})\b")
RANGE = re.compile(r"\b([A-Z]{2,3})-(\d{3}) to \1-(\d{3})\b")
NAME = re.compile(r"^[a-z0-9]+(-[a-z0-9]+)*$")
LINK = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")
SPEC_KEYS = {"name", "description", "license", "compatibility", "metadata", "allowed-tools"}
MAX_SKILL_BYTES = 20000
MAX_SKILL_LINES = 500


def read(root, rel):
    with open(os.path.join(root, rel), encoding="utf-8") as f:
        return f.read()


def table(text, heading):
    """The rows of the first table after `heading`, as lists of cells."""
    lines = text.splitlines()
    try:
        start = lines.index(heading)
    except ValueError:
        return []
    rows = []
    for line in lines[start + 1:]:
        if line.startswith("## "):
            break
        if not line.startswith("| "):
            if rows:
                break
            continue
        cells = [c.strip() for c in line.strip().strip("|").split(" | ")]
        if cells and set(cells[0]) <= set("- "):
            continue
        rows.append(cells)
    return rows[1:]  # drop the header row


def slug(heading):
    s = heading.strip().lower()
    s = re.sub(r"[^\w\- ]", "", s)
    return s.replace(" ", "-")


def anchors(text):
    return {slug(l.lstrip("#")) for l in text.splitlines() if l.startswith("#")}


def ids_in(text):
    found = set(ID.findall(text))
    for prefix, a, b in RANGE.findall(text):
        found.update(f"{prefix}-{n:03}" for n in range(int(a), int(b) + 1))
    return found


def frontmatter(text):
    if not text.startswith("---\n"):
        return None, text
    end = text.find("\n---\n", 4)
    if end < 0:
        return None, text
    fields = {}
    for line in text[4:end].splitlines():
        if ":" in line and not line.startswith(" "):
            key, value = line.split(":", 1)
            fields[key.strip()] = value.strip()
    return fields, text[end + 5:]


def principle_rows(text):
    """Each principle's row in the page that defines it: the last cell holds
    its check. Bold-name bullets have no check column."""
    rows = {}
    for line in text.splitlines():
        if line.startswith("| ") and not line.startswith("| ---"):
            cells = [c.strip() for c in line.strip().strip("|").split(" | ")]
            rows.setdefault(cells[0], cells[-1])
    return rows


def checks_named(root, cell):
    """The test files an acceptance criterion names, unless it is a
    convention: those are where the criterion runs. Only files that exist."""
    if cell.startswith("Convention:"):
        return []
    return [s for s in cell.split("`")[1::2]
            if " " not in s and re.search(r"(^|/)tests/.*\.rs$", s)
            and os.path.isfile(os.path.join(root, s))]


def criterion_is_valid(root, cell):
    if cell.startswith("Convention:"):
        return bool(cell[len("Convention:"):].strip())
    for token in cell.split("`")[1::2]:
        if not token or " " in token or os.path.isabs(token):
            continue
        norm = os.path.normpath(token)
        if norm == "." or norm.startswith("..") or norm == ".git" or norm.startswith(".git" + os.sep):
            continue
        if os.path.isfile(os.path.join(root, norm)):
            return True
    return False


def run(root, write):
    errors = []
    catalog = read(root, CATALOG)
    sources = read(root, SOURCES)
    examples = {cells[0] for cells in table(read(root, EXAMPLES), "## Good and bad examples")
                if len(cells) == 3 and cells[1] and cells[2]}

    principles = table(catalog, "## Principles")
    seen_ids, seen_names = set(), set()
    by_id = {}
    retired = {}
    for cells in principles:
        if len(cells) != 4:
            errors.append(f"{CATALOG}: a principle row needs 4 cells: {cells}")
            continue
        pid, name, defined, source = cells
        if not re.fullmatch(r"[A-Z]{2,3}-\d{3}", pid):
            errors.append(f"{CATALOG}: malformed ID {pid!r}")
        if pid in seen_ids:
            errors.append(f"{CATALOG}: duplicate ID {pid}")
        if name in seen_names:
            errors.append(f"{CATALOG}: duplicate principle name {name!r}")
        seen_ids.add(pid)
        seen_names.add(name)
        if defined.lower().startswith("superseded"):
            m_sup = re.fullmatch(r"Superseded by ([A-Z]{2,3}-\d{3})", defined)
            if not m_sup:
                errors.append(
                    f"{CATALOG}: {pid} is superseded and must name its replacement ID as 'Superseded by ID'; update the row in {CATALOG}"
                )
            else:
                retired[pid] = m_sup.group(1)
            continue
        if pid not in examples:
            errors.append(f"{EXAMPLES}: {pid} needs a good and a bad example")
        m = LINK.search(defined)
        if not m:
            errors.append(f"{CATALOG}: {pid} has no link to its definition")
            continue
        target = m.group(2)
        path, _, anchor = target.partition("#")
        rel = os.path.normpath(os.path.join(os.path.dirname(CATALOG), path))
        if not os.path.isfile(os.path.join(root, rel)):
            errors.append(f"{CATALOG}: {pid} links to a missing file {rel}")
            continue
        page = read(root, rel)
        if anchor and anchor not in anchors(page):
            errors.append(f"{CATALOG}: {pid} links to a missing heading {rel}#{anchor}")
        if not (f"| {name} |" in page or f"**{name}.**" in page or f"**{name}**" in page):
            errors.append(f"{CATALOG}: {pid} {name!r} isn't defined in {rel}")
        if f"| {source} |" not in sources:
            errors.append(f"{CATALOG}: {pid} cites {source}, which isn't in {SOURCES}")
        by_id[pid] = {"name": name, "page": rel, "anchor": anchor, "source": source}

    for pid in retired:
        visited = set()
        target = pid
        while target in retired and target not in visited:
            visited.add(target)
            target = retired[target]
        if target not in by_id:
            errors.append(
                f"{CATALOG}: {pid} is superseded by {retired[pid]}, whose replacement chain does not end at an active principle (stopped at {target}); point it to an active ID in {CATALOG}"
            )

    for pid in REQUIRED:
        if pid not in seen_ids:
            errors.append(f"{CATALOG}: principle {pid} disappeared; IDs are never deleted or reused, so restore its row and mark it superseded instead")
    for pid in sorted(seen_ids - set(REQUIRED)):
        errors.append(f"{CATALOG}: principle {pid} isn't in REQUIRED in scripts/knowledge-check.py; append it there so it can't be deleted later")

    skill_rows = table(catalog, "## Skills")
    listed = {cells[0]: cells[1] for cells in skill_rows if len(cells) >= 2}
    for pb in PLAYBOOKS:
        if pb not in listed.values():
            errors.append(f"{CATALOG}: playbook {pb} has no skill")

    skill_dir = os.path.join(root, SKILLS)
    present = sorted(d for d in os.listdir(skill_dir)
                     if os.path.isdir(os.path.join(skill_dir, d))) if os.path.isdir(skill_dir) else []
    for name in sorted(set(present) - set(listed)):
        errors.append(f"{SKILLS}/{name}: not in the catalog's skills table")
    for name in sorted(set(listed) - set(present)):
        errors.append(f"catalog names skill {name} but {SKILLS}/{name}/SKILL.md is missing; add the skill or remove it from the catalog")

    carried = {pid: [] for pid in by_id}
    for name in present:
        rel = f"{SKILLS}/{name}/SKILL.md"
        path = os.path.join(root, rel)
        if not os.path.isfile(path):
            errors.append(f"{rel}: missing")
            continue
        text = read(root, rel)
        fields, body = frontmatter(text)
        if fields is None:
            errors.append(f"{rel}: no frontmatter")
            continue
        unknown = set(fields) - SPEC_KEYS
        if unknown:
            errors.append(f"{rel}: keys outside the Agent Skills specification: {sorted(unknown)}")
        if fields.get("name") != name or not NAME.fullmatch(name) or len(name) > 64:
            errors.append(f"{rel}: name must be lowercase-hyphenated, at most 64 characters and match its directory")
        if "claude" in name or "anthropic" in name:
            errors.append(f"{rel}: a name may not contain a host's reserved word")
        desc = fields.get("description", "")
        if not 1 <= len(desc) <= 1024 or "<" in desc or ">" in desc:
            errors.append(f"{rel}: description must be 1-1024 characters with no angle brackets")
        # A plain YAML scalar ends at ": " (a mapping) or " #" (a comment),
        # and this reader takes one line, so a host's YAML parser would read
        # another description, or none (e2e-inc/e2e's skill test guards this).
        if ": " in desc or " #" in desc or desc.endswith(":") or desc[:1] in tuple("!&*-?{}[],#|>@`\"'%"):
            errors.append(f"{rel}: description must be a plain YAML scalar on one line, without \": \" or \" #\"")
        if "Use when" not in desc:
            errors.append(f"{rel}: description must say when to use the skill (\"Use when ...\")")
        for section in SECTIONS:
            if f"\n{section}\n" not in body:
                errors.append(f"{rel}: missing the section \"{section[3:]}\"")
        if len(text.encode()) > MAX_SKILL_BYTES or text.count("\n") > MAX_SKILL_LINES:
            errors.append(f"{rel}: over {MAX_SKILL_BYTES} bytes or {MAX_SKILL_LINES} lines; move detail to references/")
        for _, target in LINK.findall(body):
            if "://" in target:
                continue
            tpath = target.partition("#")[0]
            if tpath and not os.path.exists(os.path.join(os.path.dirname(path), tpath)):
                errors.append(f"{rel}: broken link {target}")
        named = ids_in(body)
        for pid in sorted(named - seen_ids):
            errors.append(f"{rel}: names {pid}, which isn't in the catalog")
        for pid in named & set(by_id):
            carried[pid].append(name)
        link = os.path.join(root, CLAUDE_SKILLS, name)
        if not (os.path.islink(link) and os.readlink(link) == f"../../{SKILLS}/{name}"):
            errors.append(f"{CLAUDE_SKILLS}/{name}: must be a link to ../../{SKILLS}/{name}")
    claude_dir = os.path.join(root, CLAUDE_SKILLS)
    if os.path.isdir(claude_dir):
        for name in sorted(set(os.listdir(claude_dir)) - set(present)):
            errors.append(f"{CLAUDE_SKILLS}/{name}: no skill of that name in {SKILLS}")

    for cells in table(catalog, "## Routing"):
        if len(cells) != 3:
            errors.append(f"{CATALOG}: a routing row needs 3 cells: {cells}")
            continue
        for skill in [cells[1]] + [s.strip() for s in cells[2].split(",")]:
            if skill and skill not in present:
                errors.append(f"{CATALOG}: routing names a missing skill {skill}; add the skill or change the routing row")

    for pid, names in carried.items():
        if not names and pid in by_id:
            errors.append(f"{pid}: no skill carries this principle")

    routed = {pid: [] for pid in by_id}
    evaluated = {pid: [] for pid in by_id}
    cases = json.loads(read(root, CASES))
    case_ids = set()
    for case in cases["cases"]:
        cid = case["id"]
        if cid in case_ids:
            errors.append(f"{CASES}: duplicate case {cid}")
        case_ids.add(cid)
        for skill in case.get("expect", []) + case.get("also", []):
            if skill not in present:
                errors.append(f"{CASES}: {cid} names a missing skill {skill}")
        for pid in case.get("principles", []):
            if pid in retired:
                continue
            if pid not in by_id:
                errors.append(f"{CASES}: {cid} names {pid}, which isn't in the catalog")
            elif case["kind"] == "behavior":
                evaluated[pid].append(cid)
            else:
                routed[pid].append(cid)

    pages = {}
    lines = [
        "# Coverage of the engineering knowledge",
        "",
        "Generated by `python3 -I -B scripts/knowledge-check.py` from the",
        "[catalog](catalog.md), the principles' pages, the skills and the",
        "[evaluation cases](../../benchmarks/skills/README.md). Don't edit it by hand.",
        "",
        "For each principle the matrix shows where it is defined, which skills",
        "carry it, where its acceptance criterion runs and which evaluation cases",
        "exercise it. \"Test\" names the suite where the criterion can be exercised;",
        "the suite doesn't necessarily enforce the whole principle. \"Review\" means",
        "a person or an independent agent holds it, for the reason its definition",
        "gives. A routing case checks that an objective loads the skill; a",
        "behavior case grades what the agent then did.",
        "",
        "| ID | Principle | Skills | Acceptance criterion runs in | Routing cases | Behavior cases |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    counts = {"checked": 0, "evaluated": 0, "routed": 0}
    for pid, p in by_id.items():
        if p["page"] not in pages:
            pages[p["page"]] = principle_rows(read(root, p["page"]))
        row_map = pages[p["page"]]
        cell = row_map.get(p["name"], "")
        if p["name"] in row_map and not criterion_is_valid(root, cell):
            errors.append(
                f'{p["page"]}: {p["name"]}: its criterion names no existing check and isn\'t marked Convention:; '
                'name the file that enforces it or start with "Convention: <why a person must judge it>"'
            )
        named = checks_named(root, cell)
        enforced = "test: " + ", ".join(f"`{c}`" for c in named) if named else "review"
        if named:
            counts["checked"] += 1
        if evaluated[pid]:
            counts["evaluated"] += 1
        if routed[pid]:
            counts["routed"] += 1
        link = f"[{p['name']}]({os.path.relpath(p['page'], 'docs/engineering')}#{p['anchor']})"
        lines.append(
            f"| {pid} | {link} | {', '.join(sorted(set(carried[pid]))) or 'none'} "
            f"| {enforced} | {', '.join(routed[pid]) or 'none'} | {', '.join(evaluated[pid]) or 'none'} |"
        )
    total = len(by_id)
    lines += [
        "",
        f"Of {total} principles, {total} are defined with examples, "
        f"{sum(1 for v in carried.values() if v)} are carried by a skill, "
        f"{counts['checked']} have an acceptance criterion that runs in a test suite, "
        f"{counts['routed']} are named by a routing case and "
        f"{counts['evaluated']} by a behavior case.",
        "",
    ]
    generated = "\n".join(lines)
    out = os.path.join(root, COVERAGE)
    current = open(out, encoding="utf-8").read() if os.path.exists(out) else ""
    if generated != current:
        if write:
            with open(out, "w", encoding="utf-8") as f:
                f.write(generated)
        else:
            errors.append(f"{COVERAGE}: out of date; run python3 -I -B scripts/knowledge-check.py")
    return errors


def main(argv):
    write = "--check" not in argv
    args = [a for a in argv if not a.startswith("--")]
    root = args[0] if args else "."
    if not os.path.isdir(root):
        print(f"knowledge-check: {root} is not a directory; pass the repository root", file=sys.stderr)
        return 2
    if not os.path.isfile(os.path.join(root, CATALOG)):
        if os.path.lexists(os.path.join(root, SKILLS)):
            print(f"knowledge-check: {SKILLS} exists but {CATALOG} is missing; restore the catalog or remove the skills",
                  file=sys.stderr)
            return 1
        print(f"knowledge-check: no {CATALOG} and no {SKILLS}, so no engineering knowledge to check")
        return 0
    errors = run(root, write)
    for e in errors:
        print(f"knowledge-check: {e}", file=sys.stderr)
    if errors:
        return 1
    print("knowledge-check: clean")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
