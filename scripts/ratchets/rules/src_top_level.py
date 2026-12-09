import os

from ._common import ARCHITECTURE, NAMESPACES, RatchetError, Workspace

SRC_TOP_LEVEL = "scripts/ratchets/src-top-level.tsv"
SRC_TOP_LEVEL_KEYS = ("src_top_level_modules", "namespace_rows")


def load_src_top_level_caps(root):
    """{key: ceiling} from SRC_TOP_LEVEL, or None when the workspace has no ceiling file."""
    path = os.path.join(root, SRC_TOP_LEVEL)
    if not os.path.isfile(path):
        return None
    caps = {}
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            at = f"{SRC_TOP_LEVEL}:{number}"
            if len(fields) != 2 or fields[0] not in SRC_TOP_LEVEL_KEYS or not fields[1].isdigit():
                raise RatchetError(
                    f"{at}: expected `({'|'.join(SRC_TOP_LEVEL_KEYS)})\\tN`, tab-separated; got {line.rstrip()!r}"
                )
            if fields[0] in caps:
                raise RatchetError(f"{at}: duplicate ceiling key {fields[0]!r}")
            caps[fields[0]] = int(fields[1])
    missing = [key for key in SRC_TOP_LEVEL_KEYS if key not in caps]
    if missing:
        raise RatchetError(f"{SRC_TOP_LEVEL}: missing required ceiling key(s): {', '.join(missing)}")
    return caps


def src_top_level_check(ws, tops):
    """(failures, improvements) for src/ top-level modules and namespaces.tsv namespace rows."""
    caps = load_src_top_level_caps(ws.root)
    if caps is None:
        return [], []
    failures, improvements = [], []
    mod_count = len(tops)
    mod_cap = caps["src_top_level_modules"]
    if mod_count > mod_cap:
        failures.append(
            f"src/ has {mod_count} top-level modules, {mod_cap} allowed; put the new module "
            f"under its owning namespace ({ARCHITECTURE}), don't add a top-level one"
        )
    elif mod_count < mod_cap:
        improvements.append(
            f"{SRC_TOP_LEVEL}: src/ has {mod_count} top-level modules, ceiling {mod_cap}; "
            f"run `python3 -I -B scripts/ratchets.py --tighten {SRC_TOP_LEVEL}`"
        )
    if ws.ns is not None:
        ns_count = len(ws.ns.layer)
        ns_cap = caps["namespace_rows"]
        if ns_count > ns_cap:
            failures.append(
                f"{NAMESPACES}: {ns_count} namespace rows, {ns_cap} allowed; put the new module "
                f"under its owning namespace ({ARCHITECTURE}), don't add a top-level one"
            )
        elif ns_count < ns_cap:
            improvements.append(
                f"{SRC_TOP_LEVEL}: {NAMESPACES} has {ns_count} namespace rows, ceiling {ns_cap}; "
                f"run `python3 -I -B scripts/ratchets.py --tighten {SRC_TOP_LEVEL}`"
            )
    return failures, improvements


def src_top_level_failures(ws, tops):
    return src_top_level_check(ws, tops)[0]


def tighten_src_top_level(root):
    """Lower each ceiling in SRC_TOP_LEVEL to its current count, never raising one."""
    caps = load_src_top_level_caps(root)
    if caps is None:
        raise RatchetError(f"{SRC_TOP_LEVEL}: file not found")
    ws = Workspace(root)
    measured = {
        "src_top_level_modules": len(ws.src_top_levels()),
        "namespace_rows": len(ws.ns.layer) if ws.ns is not None else caps["namespace_rows"],
    }
    full = os.path.join(root, SRC_TOP_LEVEL)
    with open(full, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        if row.strip() and not row.startswith("#"):
            key = row.split("\t")[0]
            rows[at] = f"{key}\t{min(caps[key], measured[key])}"
    with open(full, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


TIGHTEN = {SRC_TOP_LEVEL: tighten_src_top_level}


def run(ws, root):
    return src_top_level_check(ws, ws.src_top_levels())
