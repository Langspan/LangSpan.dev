import os
import re

from ._common import RatchetError

LIB_ALIASES = "scripts/ratchets/lib-aliases.tsv"
_LIB_USE = re.compile(r"^[ \t]*(?:#\[[^\]]*\]\s*)*((?:pub(?:\([^)]*\))?\s+)?use\s+[^;]+;)", re.M)


def load_lib_aliases(root):
    """{statement: reason} from LIB_ALIASES, or None when the workspace has no allowlist."""
    path = os.path.join(root, LIB_ALIASES)
    if not os.path.isfile(path):
        return None
    rows = {}
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            at = f"{LIB_ALIASES}:{number}"
            if len(fields) != 2 or not fields[0].startswith("use ") or not fields[0].endswith(";") or not fields[1].strip():
                raise RatchetError(f"{at}: expected `use OWNER::MODULE;\\tREASON`, tab-separated; got {line.rstrip()!r}")
            stmt = " ".join(fields[0].split())
            if stmt in rows:
                raise RatchetError(f"{at}: duplicate allowlist entry {stmt!r}")
            rows[stmt] = fields[1].strip()
    return rows


def lib_alias_failures(ws):
    """Enforce the shrink-only allowlist of compatibility aliases in src/lib.rs."""
    allowed = load_lib_aliases(ws.root)
    lib = ws.sources.get("src/lib.rs")
    if allowed is None or lib is None:
        return []
    failures, found = [], set()
    for m in _LIB_USE.finditer(lib.text):
        stmt = " ".join(m.group(1).split())
        line = lib.text.count("\n", 0, m.start(1)) + 1
        found.add(stmt)
        if stmt not in allowed:
            failures.append(
                f"src/lib.rs:{line}: compatibility alias `{stmt}` is disallowed; "
                "import the real path crate::<owner>::<module>; lib.rs re-exports no compatibility aliases"
            )
    for stmt in sorted(set(allowed) - found):
        failures.append(
            f"{LIB_ALIASES}: allowlisted alias `{stmt}` is no longer in src/lib.rs; "
            "remove its row from the shrink-only allowlist"
        )
    return failures


def run(ws, root):
    return lib_alias_failures(ws), []
