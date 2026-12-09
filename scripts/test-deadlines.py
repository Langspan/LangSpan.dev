"""Check Rust tests under DIR for raw sleeps and short (< 5 s) wait/poll ceilings.

Usage: python3 -I -B scripts/test-deadlines.py DIR [--allowlist PATH] [--tighten]

Raw sleeps and short hardcoded wait/poll ceilings flake under load. Wait on
the real signal with the shared helpers in tests/support/waits.rs using a ceiling
of at least 5 s, or mark a deliberate short-timeout test with
`// INVARIANT: <reason>` on the same line or the line above.
"""

import os
import re
import sys

LIMIT_NS = 5_000_000_000
MAX_FILE_BYTES = 4 * 1024 * 1024
DEFAULT_ALLOWLIST = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "ratchets", "test-deadlines.tsv"
)

_TOKEN = re.compile(r"//|/\*|b?r#*\"|b?\"|b?'")
_RAW = re.compile(r"b?r(#*)\"")
_CHAR = re.compile(r"b?'(?:\\.[^']*|[^\\'])'")
_INVARIANT = re.compile(r"(?://|/\*)[^\n]*\bINVARIANT:\s*\S")

_SLEEP = re.compile(r"(?:(?:std::)?thread::|(?:tokio::)?time::)?\bsleep\s*\(")
_DUR = re.compile(
    r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
)
_WAIT_CALL = re.compile(
    r"\b(wait_for|wait_until|poll_until|wait_\w+|poll_\w+|recv_timeout|with_timeout|timeout|settles)\s*\("
)
_LET_NOW_DEADLINE = re.compile(
    r"\blet\s+(?:mut\s+)?\w+\s*(?::[^=]+)?=\s*(?:std::time::)?Instant::now\(\)\s*\+\s*"
    r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
)
_LET_NAMED_DEADLINE = re.compile(
    r"\blet\s+(?:mut\s+)?\w*(?:deadline|until)\w*\s*(?::[^=]+)?=[^;\n]*\+\s*"
    r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
)
_WHILE_ELAPSED = re.compile(
    r"\bwhile\b[^{;\n]*\.elapsed\(\)\s*<=?\s*"
    r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
)

_UNIT_NS = {
    "secs": 1_000_000_000,
    "millis": 1_000_000,
    "micros": 1_000,
    "nanos": 1,
}


def _blank(text):
    return "".join(ch if ch == "\n" else " " for ch in text)


def _block_comment_end(src, start):
    depth, index, total = 1, start + 2, len(src)
    while index < total and depth:
        if src.startswith("/*", index):
            depth, index = depth + 1, index + 2
        elif src.startswith("*/", index):
            depth, index = depth - 1, index + 2
        else:
            index += 1
    return index


def strip_rust(src):
    """Blank comments, strings and char literals while preserving line numbers."""
    out, index, total = [], 0, len(src)
    while index < total:
        match = _TOKEN.search(src, index)
        if not match:
            out.append(src[index:])
            break
        out.append(src[index : match.start()])
        index, tok = match.start(), match.group()
        if tok == "//":
            end = src.find("\n", index)
            end = total if end < 0 else end
        elif tok == "/*":
            end = _block_comment_end(src, index)
        elif tok.endswith("'"):
            char_match = _CHAR.match(src, index)
            if not char_match:
                out.append(src[index : match.end()])
                index = match.end()
                continue
            end = char_match.end()
        elif "r" in tok:
            close = '"' + _RAW.match(src, index).group(1)
            end = src.find(close, match.end())
            end = total if end < 0 else end + len(close)
        else:
            end = match.end()
            while end < total and src[end] != '"':
                end += 2 if src[end] == "\\" else 1
            end = min(end + 1, total)
        out.append(_blank(src[index:end]))
        index = end
    return "".join(out)


def _call_args(code, open_paren):
    depth = 0
    start = open_paren + 1
    args = []
    for index in range(open_paren, len(code)):
        ch = code[index]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
            if depth == 0:
                args.append((start, index))
                return args
        elif ch == "," and depth == 1:
            args.append((start, index))
            start = index + 1
    return args


def _is_short(unit, raw_value):
    return int(raw_value.replace("_", "")) * _UNIT_NS[unit] < LIMIT_NS


def _has_invariant(raw_lines, *lines):
    candidates = set()
    for line in lines:
        candidates.add(line)
        candidates.add(line - 1)
    for line in candidates:
        if 1 <= line <= len(raw_lines) and _INVARIANT.search(raw_lines[line - 1]):
            return True
    return False


def format_violation(path, line, kind, detail=""):
    if kind == "sleep":
        return (
            f"{path}:{line}: raw sleep in a test; wait on the real signal with "
            "support::wait_for(...) (or mark a deliberate short-timeout test with // INVARIANT: why)"
        )
    return (
        f"{path}:{line}: short wait/poll ceiling ({detail}) under 5 s; wait on the real signal "
        "with support::wait_for(...) using >= 5 s (or mark a deliberate short-timeout test with // INVARIANT: why)"
    )


def find_violations(text):
    """Return sorted (line, kind, detail) tuples for one Rust test file."""
    code = strip_rust(text)
    raw_lines = text.splitlines()
    hits = []
    seen = set()

    for match in _SLEEP.finditer(code):
        prefix = code[max(0, match.start() - 12) : match.start()]
        if re.search(r"(?:\bfn\s+|\.)\Z", prefix):
            continue
        line = code.count("\n", 0, match.start()) + 1
        if not _has_invariant(raw_lines, line) and (line, "sleep") not in seen:
            hits.append((line, "sleep", ""))
            seen.add((line, "sleep"))

    for match in _WAIT_CALL.finditer(code):
        prefix = code[max(0, match.start() - 12) : match.start()]
        if re.search(r"\bfn\s+\Z", prefix):
            continue
        name = match.group(1)
        call_line = code.count("\n", 0, match.start()) + 1
        args = _call_args(code, match.end() - 1)
        for index, (start, end) in enumerate(args):
            if name == "settles" and index != 2:
                continue
            segment = code[start:end]
            if re.match(r"^\s*(?:async\s+)?(?:move\s+)?\|", segment):
                continue
            for dur in _DUR.finditer(segment):
                if _is_short(dur.group(1), dur.group(2)):
                    line = code.count("\n", 0, start + dur.start()) + 1
                    if not _has_invariant(raw_lines, line, call_line) and (line, "short") not in seen:
                        hits.append((line, "short", dur.group(0)))
                        seen.add((line, "short"))

    for pattern in (_LET_NOW_DEADLINE, _LET_NAMED_DEADLINE, _WHILE_ELAPSED):
        for match in pattern.finditer(code):
            if _is_short(match.group(1), match.group(2)):
                line = code.count("\n", 0, match.start()) + 1
                detail = f"Duration::from_{match.group(1)}({match.group(2)})"
                if not _has_invariant(raw_lines, line) and (line, "short") not in seen:
                    hits.append((line, "short", detail))
                    seen.add((line, "short"))

    hits.sort()
    return hits


def _is_support_helper(root, path):
    rel = os.path.relpath(path, root).replace(os.sep, "/")
    return rel == "support" or rel.startswith("support/")


def load_allowlist(path):
    allowed = {}
    if not os.path.exists(path):
        return allowed
    with open(path, encoding="utf-8") as listing:
        for number, line in enumerate(listing, 1):
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            fields = line.split("\t")
            if len(fields) != 2 or not fields[1].isdigit():
                raise SystemExit(
                    f"{path}:{number}: expected PATH<TAB>COUNT, found {line!r}"
                )
            allowed[fields[0]] = int(fields[1])
    return allowed


def scan(root):
    found = {}
    for directory, _, files in os.walk(root):
        for name in sorted(files):
            if not name.endswith(".rs"):
                continue
            path = os.path.join(directory, name)
            if _is_support_helper(root, path):
                continue
            if os.path.getsize(path) > MAX_FILE_BYTES:
                raise SystemExit(
                    f"{path} is over {MAX_FILE_BYTES} bytes; check what wrote it"
                )
            with open(path, encoding="utf-8") as source:
                hits = find_violations(source.read())
            if hits:
                found[os.path.normpath(path).replace(os.sep, "/")] = hits
    return found


def parse_args(argv):
    args = argv[1:]
    allowlist_path = DEFAULT_ALLOWLIST
    tighten = False
    if "--allowlist" in args:
        at = args.index("--allowlist")
        if at + 1 >= len(args):
            raise SystemExit("usage: test-deadlines.py DIR [--allowlist PATH] [--tighten]")
        allowlist_path = args[at + 1]
        del args[at : at + 2]
    if "--tighten" in args:
        args.remove("--tighten")
        tighten = True
    if len(args) != 1:
        raise SystemExit("usage: test-deadlines.py DIR [--allowlist PATH] [--tighten]")
    return os.path.normpath(args[0]), allowlist_path, tighten


def tighten_allowlist(root, allowlist_path):
    if not os.path.exists(allowlist_path):
        return
    load_allowlist(allowlist_path)
    found = scan(root)
    prefix = root.replace(os.sep, "/").rstrip("/") + "/"
    with open(allowlist_path, encoding="utf-8") as listing:
        raw = listing.read()
    out = []
    for line in raw.splitlines():
        if not line or line.startswith("#"):
            out.append(line)
            continue
        raw_path, raw_count = line.split("\t")
        norm = os.path.normpath(raw_path).replace(os.sep, "/")
        if not norm.startswith(prefix):
            out.append(line)
            continue
        new_count = min(int(raw_count), len(found.get(norm, [])))
        if new_count > 0:
            out.append(f"{raw_path}\t{new_count}")
    with open(allowlist_path, "w", encoding="utf-8") as listing:
        listing.write("".join(row + "\n" for row in out))


def main(argv):
    root, allowlist_path, tighten = parse_args(argv)
    if tighten:
        tighten_allowlist(root, allowlist_path)
        return 0
    found = scan(root)
    prefix = root.replace(os.sep, "/").rstrip("/") + "/"
    allowed = {
        os.path.normpath(path).replace(os.sep, "/"): count
        for path, count in load_allowlist(allowlist_path).items()
        if os.path.normpath(path).replace(os.sep, "/").startswith(prefix)
    }
    errors, improvements = [], []
    for path in sorted(set(found) | set(allowed)):
        hits = found.get(path, [])
        ceiling = allowed.get(path, 0)
        if len(hits) > ceiling:
            if ceiling > 0:
                errors.append(
                    f"{path}: {len(hits)} test-deadline violation(s), {ceiling} allowed in "
                    f"{os.path.basename(allowlist_path)}"
                )
            for line, kind, detail in hits:
                errors.append(format_violation(path, line, kind, detail))
        elif len(hits) < ceiling:
            improvements.append(
                f"{path}: {len(hits)} test-deadline violation(s), ceiling {ceiling}; "
                f"run `python3 -I -B scripts/test-deadlines.py {root} --tighten`"
            )
    for line in improvements:
        print(f"improved: {line}")
    if errors:
        for line in errors:
            print(line, file=sys.stderr)
        return 1
    total = sum(len(hits) for hits in found.values())
    print(
        f"test-deadlines.py: {total} allowlisted violation(s) in {root}, "
        f"as {os.path.basename(allowlist_path)} allows"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
