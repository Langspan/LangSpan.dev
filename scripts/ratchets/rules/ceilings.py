import os

from ._common import RatchetError, STRING_ERRORS, Workspace, load_crate_rows

STR_IDS = "scripts/ratchets/str-ids.tsv"


CEILINGS = (
    (STRING_ERRORS, "string_errors", "`Result<_, String>` signatures", "Return a typed error instead of String", True),
    (STR_IDS, "str_ids", "signatures with a `&str` ID parameter", "Take &WorkspaceId or &SessionId instead", False),
)


def _ceiling(ws, allowed, name, method, what, how, all_crates):
    """(failures, improvements) of each crate's count against its row in NAME."""
    failures, improvements, totals = [], [], {}
    for path, source in sorted(ws.sources.items()):
        totals.setdefault(ws.crate_of[path], []).append((path, getattr(source, method)()))
    for crate, counts in sorted(totals.items()):
        if not all_crates and crate not in allowed:
            continue
        actual, base = sum(n for _, n in counts), allowed.get(crate, 0)
        if actual > base:
            files = ", ".join(f"{p} {n}" for p, n in counts if n)
            failures.append(f"crate {crate}: {actual} {what}, baseline {base}, {actual - base} more; in: {files}. {how}")
        elif actual < base:
            improvements.append(
                f"crate {crate}: {actual} {what}, baseline {base}; set its row in {name} to {actual} "
                f"or run `python3 -I -B scripts/ratchets.py --tighten {name}`"
            )
    return failures, improvements


def _tighten_ceiling(root, name, method):
    """Lower each row of NAME to its crate's current count, never raising one."""
    full = os.path.join(root, name)
    if not os.path.isfile(full):
        raise RatchetError(f"{name}: file not found")
    caps = load_crate_rows(root, name)
    ws = Workspace(root)
    counts = {}
    for path, source in ws.sources.items():
        crate = ws.crate_of[path]
        counts[crate] = counts.get(crate, 0) + getattr(source, method)()
    with open(full, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        if row.strip() and not row.startswith("#"):
            crate = row.split("\t")[0]
            rows[at] = f"{crate}\t{min(caps[crate], counts.get(crate, 0))}"
    with open(full, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


def tighten_string_errors(root):
    _tighten_ceiling(root, STRING_ERRORS, "string_errors")


def tighten_str_ids(root):
    _tighten_ceiling(root, STR_IDS, "str_ids")


TIGHTEN = {
    STRING_ERRORS: tighten_string_errors,
    STR_IDS: tighten_str_ids,
}


def run(ws, root):
    failures, improvements = [], []
    for name, *rule in CEILINGS:
        grown, shrunk = _ceiling(ws, load_crate_rows(root, name), name, *rule)
        failures, improvements = failures + grown, improvements + shrunk
    return failures, improvements
