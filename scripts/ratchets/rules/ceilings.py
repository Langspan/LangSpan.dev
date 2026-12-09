from ._common import STRING_ERRORS, load_crate_rows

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
            improvements.append(f"crate {crate}: {actual} {what}, baseline {base}; set its row in {name} to {actual}")
    return failures, improvements


def run(ws, root):
    failures, improvements = [], []
    for name, *rule in CEILINGS:
        grown, shrunk = _ceiling(ws, load_crate_rows(root, name), name, *rule)
        failures, improvements = failures + grown, improvements + shrunk
    return failures, improvements
