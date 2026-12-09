import ast
import os
import re

from ._common import RatchetError, Source, _block_end, _matching_brace, strip

REGISTRIES = "scripts/ratchets/registries.tsv"


_HOST_LITERAL_OPEN = re.compile(r"(?<!\w)Host\s*\{")
_TYPE_DECL_KEYWORDS = {"struct", "impl", "for"}
_PREV_WORD = re.compile(r"\b(\w+)\Z")
_IMPL_VENDOR = re.compile(r"\bimpl\s+Vendor\s*\{")
_MATCH_KW = re.compile(r"(?<!\.)(?<!::)(?<!#)\bmatch\b")
_VENDOR_ARM_VARIANT = re.compile(r"\b(?:Vendor|Self)\s*::\s*[A-Z]\w*\b")
_CHECK_RULE_CALL = re.compile(
    r"^\s*failures\s*(?:\+=|,\s*improvements\s*=\s*\(?\s*failures\s*\+.*,\s*improvements\s*\+)"
)


def _count_host_literals(text):
    """Count production `Host {` struct literals, excluding declarations and `#[cfg(test)]`."""
    clean = Source(text).text
    return sum(
        1
        for m in _HOST_LITERAL_OPEN.finditer(clean)
        if not ((w := _PREV_WORD.search(clean[: m.start()].rstrip())) and w.group(1) in _TYPE_DECL_KEYWORDS)
    )


def _count_vendor_match_arms(text):
    """Count `Self::Variant` and `Vendor::Variant` in `match` arm heads inside `impl Vendor`."""
    clean, total = strip(text), 0
    for impl in _IMPL_VENDOR.finditer(clean):
        body = clean[impl.end() - 1 : _matching_brace(clean, impl.end() - 1)]
        for m in _MATCH_KW.finditer(body):
            brace = _block_end(body, m.end())
            if brace is None or body[brace] != "{":
                continue
            end = _matching_brace(body, brace)
            i, arm_start, depth, in_rhs, rhs_block = brace + 1, brace + 1, 0, False, False
            while i < end:
                c = body[i]
                if c in "([{":
                    if depth == 0 and in_rhs and c == "{" and not body[arm_start:i].strip():
                        rhs_block = True
                    depth += 1
                elif c in ")]}":
                    depth -= 1
                    if depth == 0 and in_rhs and rhs_block and c == "}":
                        in_rhs, rhs_block, arm_start = False, False, i + 1
                elif depth == 0 and not in_rhs and body.startswith("=>", i):
                    total += len(_VENDOR_ARM_VARIANT.findall(body[arm_start:i]))
                    in_rhs, rhs_block, arm_start = True, False, i + 2
                    i += 1
                elif depth == 0 and c == ",":
                    in_rhs, rhs_block, arm_start = False, False, i + 1
                i += 1
    return total


def _count_check_rule_calls(text):
    """Count rule calls wired into top-level `def check`."""
    try:
        tree = ast.parse(text)
    except SyntaxError as e:
        raise RatchetError(f"cannot parse Python for check_rule_calls: {e}") from None
    lines = text.splitlines()
    for node in tree.body:
        if isinstance(node, ast.FunctionDef) and node.name == "check":
            return sum(
                1 for line in lines[node.lineno - 1 : node.end_lineno]
                if _CHECK_RULE_CALL.match(line)
            )
    return 0


def _count_namespace_role_allow(text):
    """Count `role` and `allow` rows using the same tokenization as parse_namespaces."""
    return sum(
        1
        for line in text.split("\n")
        for row in (line.split(),)
        if row and not row[0].startswith("#") and row[0] in ("role", "allow")
    )


REGISTRY_METRICS = {
    "mcp_tool_names": (lambda text: text.count('"langspan_'), '`"langspan_` MCP tool name occurrences'),
    "host_literals": (_count_host_literals, "production `Host {` struct literals"),
    "vendor_match_arms": (_count_vendor_match_arms, "`Vendor` match-arm occurrences"),
    "check_rule_calls": (_count_check_rule_calls, "rule calls inside `check()`"),
    "role_and_allow_rows": (_count_namespace_role_allow, "`role` and `allow` rows"),
    "non_blank_lines": (lambda text: sum(1 for line in text.splitlines() if line.strip()), "non-blank lines"),
}


def load_registry_caps(root):
    """[(path, metric, ceiling)] from REGISTRIES, or None when absent."""
    full = os.path.join(root, REGISTRIES)
    if not os.path.exists(full):
        return None
    rows, seen = [], set()
    with open(full, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            at = f"{REGISTRIES}:{number}"
            if len(fields) != 3 or fields[1] not in REGISTRY_METRICS or not fields[2].isdigit():
                raise RatchetError(
                    f"{at}: expected `PATH\\tMETRIC\\tN`, tab-separated with metric in "
                    f"({', '.join(REGISTRY_METRICS)}); got {line.rstrip()!r}"
                )
            key = (fields[0], fields[1])
            if key in seen:
                raise RatchetError(f"{at}: duplicate registry row {fields[0]!r} {fields[1]!r}")
            seen.add(key)
            rows.append((fields[0], fields[1], int(fields[2])))
    return rows


def _registry_counts(root, rows):
    """Yield (path, metric, cap, actual) for each row; actual is None when missing."""
    for path, metric, cap in rows:
        full = os.path.join(root, path)
        if not os.path.isfile(full):
            yield path, metric, cap, None
            continue
        with open(full, encoding="utf-8") as f:
            yield path, metric, cap, REGISTRY_METRICS[metric][0](f.read())


def _registry_ceiling(root):
    """(failures, improvements) of each catch-all registry against its row in REGISTRIES."""
    rows = load_registry_caps(root)
    if rows is None:
        return [], []
    failures, improvements = [], []
    for path, metric, cap, actual in _registry_counts(root, rows):
        if actual is None:
            failures.append(
                f"{REGISTRIES}: watched file {path} is missing (metric {metric}, ceiling {cap}); "
                f"restore {path} or update {REGISTRIES}"
            )
            continue
        what = REGISTRY_METRICS[metric][1]
        if actual > cap:
            failures.append(
                f"{path}: {actual} {what}, ceiling {cap}; "
                f"put the new item in its own file/module instead of growing this catch-all registry"
            )
        elif actual < cap:
            improvements.append(
                f"{path}: {actual} {what}, ceiling {cap}; "
                f"run `python3 -I -B scripts/ratchets.py --tighten {REGISTRIES}`"
            )
    return failures, improvements


def tighten_registries(root):
    """Lower each row of REGISTRIES to its current count, never raising one."""
    rows = load_registry_caps(root)
    if rows is None:
        raise RatchetError(f"{REGISTRIES}: file not found")
    counts = {}
    for path, metric, cap, actual in _registry_counts(root, rows):
        if actual is None:
            raise RatchetError(f"{REGISTRIES}: watched file {path} is missing; cannot tighten")
        counts[(path, metric)] = min(cap, actual)
    table = os.path.join(root, REGISTRIES)
    with open(table, encoding="utf-8") as f:
        lines = f.read().split("\n")
    for at, line in enumerate(lines):
        stripped = line.strip()
        if stripped and not stripped.startswith("#"):
            path, metric, _ = line.split("\t")
            lines[at] = f"{path}\t{metric}\t{counts[(path, metric)]}"
    with open(table, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


TIGHTEN = {REGISTRIES: tighten_registries}

def run(ws, root):
    return _registry_ceiling(root)
