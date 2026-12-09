import os

from ._common import Source, UNCOUNTED_DIRS, Workspace, _git, _new_comments, load_crate_rows

SUPPRESSIONS = "scripts/ratchets/suppressions.tsv"


def _new_sites(root, files):
    """PATH:LINE of sites added in the work tree, untracked files, or since upstream's merge base."""
    out = _new_comments(root, files)
    untracked = _git(root, "ls-files", "--others", "--exclude-standard", "-z")
    if untracked:
        new_files = {p for p in untracked.split("\0") if p}
        out += [
            f"{p}:{n}"
            for p, lines in sorted(files.items())
            if p in new_files
            for n in lines
            if f"{p}:{n}" not in out
        ]
    return out


TEST_CODE_ROW = "tests"
TEST_CODE_DIRS = ("tests", "benches")


def test_suppression_sites(ws):
    """{path: [line, ...]} of the `allow` and `expect` attributes in test code."""
    out = {path: source.test_suppression_lines() for path, source in ws.sources.items()}
    for path, source in ws.test_sources.items():
        out[path] = sorted(source.suppression_lines() + source.test_suppression_lines())
    crates = os.path.join(ws.root, "crates")
    bases = [""] + sorted("crates/" + d for d in (os.listdir(crates) if os.path.isdir(crates) else ()))
    for base in bases:
        for top in TEST_CODE_DIRS:
            for here, subdirs, files in os.walk(os.path.join(ws.root, base, top)):
                subdirs[:] = sorted(d for d in subdirs if d not in UNCOUNTED_DIRS)
                for f in sorted(files):
                    if f.endswith(".rs"):
                        path = os.path.relpath(os.path.join(here, f), ws.root).replace(os.sep, "/")
                        with open(os.path.join(ws.root, path), encoding="utf-8") as fh:
                            source = Source(fh.read())
                        out[path] = sorted(source.suppression_lines() + source.test_suppression_lines())
    return {p: lines for p, lines in sorted(out.items()) if lines}


def _suppression_ceiling(ws):
    """(failures, improvements) of each crate's lint suppressions, and test code's, against SUPPRESSIONS."""
    allowed = load_crate_rows(ws.root, SUPPRESSIONS)
    by_crate = {}
    for path, source in sorted(ws.sources.items()):
        by_crate.setdefault(ws.crate_of[path], {})[path] = source.suppression_lines()
    failures, improvements = [], []
    for crate, files in sorted(by_crate.items()):
        actual, cap = sum(map(len, files.values())), allowed.get(crate, 0)
        if actual > cap:
            non_empty = {p: ls for p, ls in files.items() if ls}
            new = _new_sites(ws.root, non_empty)
            if new:
                where = f"new: {', '.join(new[:10])}"
            elif actual <= 10:
                where = "in: " + ", ".join(
                    f"{p}:{n}" for p, ls in sorted(non_empty.items()) for n in ls
                )
            else:
                top = sorted(non_empty.items(), key=lambda f: (-len(f[1]), f[0]))[:5]
                where = "in: " + ", ".join(f"{p} ({len(ls)})" for p, ls in top)
            failures.append(
                f"crate {crate}: {actual} lint suppressions, cap {cap}, {actual - cap} more; "
                f"{where}. Fix the warning instead of adding #[allow]/#[expect]"
            )
        elif actual < cap:
            improvements.append(
                f"crate {crate}: {actual} lint suppressions, cap {cap}; "
                f"run `python3 -I -B scripts/ratchets.py --tighten {SUPPRESSIONS}`"
            )
    tests = test_suppression_sites(ws)
    actual, cap = sum(map(len, tests.values())), allowed.get(TEST_CODE_ROW, 0)
    if actual > cap:
        new = _new_sites(ws.root, tests)
        top = sorted(tests.items(), key=lambda f: (-len(f[1]), f[0]))[:5]
        where = f"new: {', '.join(new[:10])}" if new else "in: " + ", ".join(f"{p} ({len(ls)})" for p, ls in top)
        failures.append(
            f"test code: {actual} lint suppressions, cap {cap}, {actual - cap} more; {where}. "
            "Use the helper, remove it, or move it where every test that loads it uses it, "
            "instead of adding #[allow]/#[expect]"
        )
    elif actual < cap:
        improvements.append(
            f"test code: {actual} lint suppressions, cap {cap}; "
            f"run `python3 -I -B scripts/ratchets.py --tighten {SUPPRESSIONS}`"
        )
    return failures, improvements


def tighten_suppressions(root):
    """Lower each row of SUPPRESSIONS to its crate's current count, never raising one."""
    ws, full = Workspace(root), os.path.join(root, SUPPRESSIONS)
    caps = load_crate_rows(root, SUPPRESSIONS)
    counts = {TEST_CODE_ROW: sum(map(len, test_suppression_sites(ws).values()))}
    for path, source in ws.sources.items():
        crate = ws.crate_of[path]
        counts[crate] = counts.get(crate, 0) + source.suppressions()
    with open(full, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        crate = row.split("\t")[0]
        if row.strip() and not row.startswith("#"):
            rows[at] = f"{crate}\t{min(caps[crate], counts.get(crate, 0))}"
    with open(full, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


TIGHTEN = {SUPPRESSIONS: tighten_suppressions}

def run(ws, root):
    return _suppression_ceiling(ws)
