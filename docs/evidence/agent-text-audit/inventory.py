"""Extract normative claims from agent-facing text and classify them heuristically.
Usage: python3 -I -B inventory.py ROOT OUTDIR [OVERRIDES.tsv]"""
import csv, os, re, subprocess, sys

root, rev, out = sys.argv[1], sys.argv[2], sys.argv[3]
overrides = {}
if len(sys.argv) > 4:
    with open(sys.argv[4], encoding="utf-8") as f:
        for row in csv.reader(f, delimiter="\t"):
            if row and not row[0].startswith("#"):
                overrides.setdefault((row[0], int(row[1])), []).append(row[2:])
files = subprocess.check_output(["git", "-C", root, "ls-tree", "-r", "--name-only", rev], text=True).split("\n")
scope = [f for f in files if f in (
    "AGENTS.md", "CLAUDE.md", "docs/mission.md", "docs/engineering.md", "docs/engineering-standard.md",
    "docs/writing-style.md", "docs/positioning.md", "docs/development-process.md", "docs/architecture.md",
    ".agents/product-marketing.md")
    or (f.startswith(".agents/skills/") and f.endswith(".md"))
    or (f.startswith("docs/engineering/") and f.endswith(".md"))
    or (f.startswith(".claude/agents/") and f.endswith(".md"))
    or f == ".claude/settings.json" or f.startswith((".cursor/", ".cursorrules"))
    or (f.startswith("docs/") and f.endswith(".md"))
    or f.startswith(".github/skills/") and f.endswith(".md")]
NORM = re.compile(r"\b(must|never|always|don'?t|do not|keep|use|avoid|should|only|prefer|follow|"
                  r"write|run|put|state|record|name|retain|load|read|invoke|ask|stop|check|add|"
                  r"delete|cut|replace|start|leave|treat|report|freeze|separate|label|link)\b", re.I)
IMPERATIVE = re.compile(r"^\s*(?:[-*]|\d+\.)?\s*(?:\*\*[^*]+\*\*\s*)?([A-Z][a-z]+)\b")
VERBS = set("""Use Keep Write Run Put State Record Name Retain Load Read Invoke Ask Stop Check Add Delete Cut
Replace Start Leave Treat Report Freeze Separate Label Link Don't Never Always Avoid Prefer Follow Define
Trace Pick Propose Make Turn Find Measure Compare Prove Give Show Split Choose Set Lead Address Spell Judge
Render Present Reach Describe Mark Fill Move Open Prefer Restate Remove Wait Commit Land Push Review""".split())
CHECK = re.compile(r"(tests/[\w/]+\.rs|scripts/[\w./-]+\.(?:py|sh)|\.claude/settings\.json|clippy|deny\.toml|"
                   r"ratchet|knowledge-check|content-check|gen-docs|generated|CI fails|the check fails|enforces|holds .* to)", re.I)
ENFORCE = re.compile(r"(word budget|bytes|characters|at most \d|under \d|within the first|sentence case|backticks?|"
                     r"code font|e\.g\.|i\.e\.|etc\.|whitelist|blacklist|utilize|leverage|sanity check|click here|"
                     r"exclamation|successfully|frontmatter|description|must link|resolves|unique|well formed|"
                     r"American English|Conventional Commits|72 characters|session link|Claude-Session|claude\.ai|"
                     r"filler|\"simply\"|\"just\"|stdout|stderr|--no-verify|force|secret|\.env)", re.I)
def reach(root, rev, files):
    tracked = set(files)
    start = ["AGENTS.md", "CLAUDE.md"]
    via = {f: "root" for f in start}
    queue = list(start)
    link = re.compile(r"\]\(([^)#\s]+)(?:#[^)]*)?\)|^@(\S+)", re.M)
    while queue:
        cur = queue.pop(0)
        try:
            text = subprocess.check_output(["git", "-C", root, "show", f"{rev}:{cur}"]).decode("utf-8", "replace")
        except subprocess.CalledProcessError:
            continue
        targets = [a or b for a, b in link.findall(text)]
        if cur == "docs/engineering/catalog.md":
            targets += [f"/.agents/skills/{d}/SKILL.md" for d in re.findall(r"`?([a-z-]+)`?", text)]
        for t in targets:
            if "://" in t:
                continue
            n = os.path.normpath(os.path.join(os.path.dirname(cur), t)) if not t.startswith("/") else t.lstrip("/")
            if n.startswith(".claude/skills/"):
                n = n.replace(".claude/skills/", ".agents/skills/", 1)
            if os.path.normpath(n) in tracked and n not in via and not n.startswith("docs/evidence/"):
                via[n] = cur
                queue.append(n)
    return via

claims = []
inv = []
via = reach(root, rev, [f for f in files if f])
for path in scope:
    text = subprocess.check_output(["git", "-C", root, "show", f"{rev}:{path}"]).decode("utf-8")
    fence = False
    n_total = n_rest = n_enf = n_judg = 0
    enforced_by = set()
    for i, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        if s.startswith("```"):
            fence = not fence; continue
        forced = (path, i) in overrides
        if forced:
            pass
        elif fence or not s or s.startswith("#") or s.startswith("<!--") or s.startswith("| ---") or s.startswith("---") \
           or re.match(r"^(name|description):", s) or path.endswith(".json"):
            continue
        if not forced and s.startswith("|") and not re.search(r"\b(must|never|don'?t|do not|should|only|always)\b", s, re.I):
            continue
        m = IMPERATIVE.match(line)
        if not forced and not (NORM.search(s) or (m and m.group(1) in VERBS)):
            continue
        claim = re.sub(r"\s+", " ", re.sub(r"[`*\[\]]|\(\S+?\)", "", s))[:110]
        chk = CHECK.search(s) if re.search(r"\b(must|never|always|don'?t|do not|keep|only|fails?|refuses?|holds?|enforces?|checks?)\b", s, re.I) else None
        manual_file = path in ("AGENTS.md", "CLAUDE.md", "docs/mission.md")
        if manual_file and (path, i) not in overrides:
            continue
        if (path, i) in overrides:
            for o in overrides[(path, i)]:
                cls, enf, act, txt = o[0], o[1], o[2], o[3] if len(o) > 3 else claim
                n_total += 1
                n_rest += cls == "restates"; n_enf += cls == "enforceable"; n_judg += cls == "judgment"
                if cls == "restates" and enf: enforced_by.add(enf)
                claims.append([path, i, txt, cls, enf, act, "manual"])
            continue
        elif chk:
            cls, enf, act = "restates", chk.group(1), "shorten"
        elif ENFORCE.search(s):
            cls, enf, act = "enforceable", "proposed: lint (not built)", "keep"
        else:
            cls, enf, act = "judgment", "", "keep"
        if path.startswith(".agents/skills/") and act == "delete":
            act = "keep"  # skills wait for the ablation
        if path.startswith(".agents/skills/"):
            act = act + " (skill: ablation decides)"
        n_total += 1
        n_rest += cls == "restates"; n_enf += cls == "enforceable"; n_judg += cls == "judgment"
        if cls == "restates" and enf: enforced_by.add(enf)
        prov = "manual" if (path, i) in overrides else "heuristic: validate before converting or deleting"
        claims.append([path, i, claim, cls, enf, act, prov])
    inv.append([path, len(text.encode()), n_total, n_rest, n_enf, n_judg, "; ".join(sorted(enforced_by)),
                f"linked from {via[path]}" if path in via and via[path] != "root" else ("root" if path in via else "no link path from AGENTS.md or CLAUDE.md")])
# settings.json deny rules are enforcement, not prose
os.makedirs(out, exist_ok=True)
with open(os.path.join(out, "inventory.csv"), "w", newline="", encoding="utf-8") as f:
    w = csv.writer(f, lineterminator="\n"); w.writerow(["path","bytes","claims_total","restates_code","enforceable","judgment","already_enforced_by","reachable_via"]); w.writerows(inv)
CORE = ("AGENTS.md", "CLAUDE.md", ".agents/", ".claude/", ".github/", ".cursor", "docs/mission.md", "docs/engineering",
        "docs/writing-style.md", "docs/positioning.md", "docs/development-process.md", "docs/architecture.md")
def group(c):
    if c[0].startswith(CORE): return "claims.csv"
    if c[0].startswith("docs/evidence/"): return "claims-docs-evidence.csv"
    if c[0].startswith("docs/adr/"): return "claims-docs-adr.csv"
    return "claims-docs-other.csv"
for name in ("claims.csv", "claims-docs-evidence.csv", "claims-docs-adr.csv", "claims-docs-other.csv"):
    with open(os.path.join(out, name), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n"); w.writerow(["path","line","claim","class","enforcement","action","provenance"])
        w.writerows(c for c in claims if group(c) == name)
tot = [sum(r[k] for r in inv) for k in (1,2,3,4,5)]
print("files", len(inv), "bytes", tot[0], "claims", tot[1], "restates", tot[2], "enforceable", tot[3], "judgment", tot[4])
