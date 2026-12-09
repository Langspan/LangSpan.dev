from bisect import bisect_right
import os
import re

from ._common import load_crate_rows, strip

TEST_BIN_WRITES = "scripts/ratchets/test-bin-writes.tsv"
TEST_EXEC_MODES = "scripts/ratchets/test-exec-modes.tsv"


_TEST_WRITE = re.compile(r"\b(fs\s*::\s*write|File\s*::\s*create)\s*\(")
_SET_PERM = re.compile(r"(\.)?\s*(?:\w+\s*::\s*)*set_permissions\s*\(")
_EXEC_MODE = re.compile(r"\b0o7[0-7]{2}\b")
_BIN_PATH_LITERAL = re.compile(r'"[^"]*(?:bin/|tools/)')
_MODE_CALL = re.compile(r"\.\s*mode\s*\(")
_CHMOD_EXEC = re.compile(r"\bchmod\s+(?:-\w+\s+)*(?:[ugoa]*\+[rwst]*x|0?7(?!00\b)[0-7]{2}\b)")


def _call_span(code, open_paren):
    depth, first_comma = 0, None
    for j in range(open_paren, len(code)):
        c = code[j]
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return first_comma if first_comma is not None else j, j
        elif c == "," and depth == 1 and first_comma is None:
            first_comma = j
    return len(code), len(code)


def _norm_target(expr):
    expr = " ".join(expr.split())
    while expr.startswith("&"):
        expr = expr[1:].lstrip()
        if expr.startswith("mut "):
            expr = expr[4:].lstrip()
    return expr


def _scan_test_executable_writes(raw):
    marked = strip(raw, mark=True)
    code = strip(raw)
    no_comments = "".join(" " if m == "\x01" else c for c, m in zip(raw, marked))
    starts = [0]
    for line in code.split("\n"):
        starts.append(starts[-1] + len(line) + 1)
    hard_hits, bin_hits = [], []
    for m in _TEST_WRITE.finditer(code):
        call = re.sub(r"\s+", "", m.group(1))
        line = bisect_right(starts, m.start())
        arg1_end, close = _call_span(code, m.end() - 1)
        arg1 = no_comments[m.end() : arg1_end]
        end_line = bisect_right(starts, close) - 1
        window_end = starts[min(end_line + 4, len(starts) - 1)]
        perm_hit = False
        for pm in _SET_PERM.finditer(code, close + 1, window_end):
            p_arg1_end, p_close = _call_span(code, pm.end() - 1)
            if _EXEC_MODE.search(code, pm.end(), p_close):
                if pm.group(1) == "." or _norm_target(arg1) == _norm_target(no_comments[pm.end() : p_arg1_end]):
                    perm_hit = True
                    break
        if perm_hit:
            hard_hits.append((line, call))
        elif _BIN_PATH_LITERAL.search(arg1):
            bin_hits.append((line, call))
    return hard_hits, bin_hits


def _scan_raw_exec_modes(raw):
    """Lines that make a file executable by hand: `set_permissions` or `.mode` with an
    exec mode other than 0o700 (the private-directory mode), or `chmod +x` / `chmod 7NN`."""
    code = strip(raw)
    marked = strip(raw, mark=True)
    no_comments = "".join(" " if m == "\x01" else c for c, m in zip(raw, marked))
    starts = [0]
    for line in code.split("\n"):
        starts.append(starts[-1] + len(line) + 1)
    lines = []
    for call in (_SET_PERM, _MODE_CALL):
        for m in call.finditer(code):
            close = _call_span(code, m.end() - 1)[1]
            if any(e.group() != "0o700" for e in _EXEC_MODE.finditer(code, m.end(), close)):
                lines.append(bisect_right(starts, m.end()))
    lines += [bisect_right(starts, m.start()) for m in _CHMOD_EXEC.finditer(no_comments)]
    return sorted(lines)


def test_raw_exec_mode_failures(root):
    """tests/**: each file's hand-made executables against its shrink-only
    row of TEST_EXEC_MODES (no row allows none)."""
    tests_dir = os.path.join(root, "tests")
    if not os.path.isdir(tests_dir):
        return []
    allowed = load_crate_rows(root, TEST_EXEC_MODES)
    found = {}
    for here, subdirs, files in os.walk(tests_dir):
        subdirs[:] = sorted(d for d in subdirs if not (here == tests_dir and d in ("support", "fixtures")))
        for f in sorted(files):
            if f.endswith(".rs"):
                full = os.path.join(here, f)
                with open(full, encoding="utf-8") as fh:
                    lines = _scan_raw_exec_modes(fh.read())
                if lines:
                    found[os.path.relpath(full, root).replace(os.sep, "/")] = lines
    failures = []
    for path in sorted(found.keys() | allowed.keys()):
        lines, cap = found.get(path, []), allowed.get(path, 0)
        if len(lines) > cap:
            failures += [
                f"{path}:{line}: makes a file executable by hand ({len(lines)} in this file, "
                f"allowlist {cap}); use support::write_prewarmed_executable(path, body), which "
                "pre-warms the stub so a timed call never waits for macOS's first-run scan (#1377)"
                for line in lines
            ]
        elif len(lines) < cap:
            action = f"lower the count to {len(lines)}" if lines else "remove the row"
            failures.append(f"{TEST_EXEC_MODES}: {path} has {len(lines)} hand-made "
                            f"executables, allowlist {cap}; {action}")
    return failures


def test_executable_write_failures(root):
    tests_dir = os.path.join(root, "tests")
    if not os.path.isdir(tests_dir):
        return []
    allowed = load_crate_rows(root, TEST_BIN_WRITES)
    failures, bin_hits_by_file = [], {}
    for here, subdirs, files in os.walk(tests_dir):
        subdirs[:] = sorted(d for d in subdirs if not (here == tests_dir and d in ("support", "fixtures")))
        for f in sorted(files):
            if not f.endswith(".rs"):
                continue
            full = os.path.join(here, f)
            path = os.path.relpath(full, root).replace(os.sep, "/")
            with open(full, encoding="utf-8") as fh:
                hard_hits, bin_hits = _scan_test_executable_writes(fh.read())
            for line, call in hard_hits:
                failures.append(
                    f"{path}:{line}: writes a fixture executable with {call}, "
                    "which follows a symlink to the real tool; use support::write_executable(path, body)"
                )
            if bin_hits:
                bin_hits_by_file[path] = bin_hits
    for path in sorted(bin_hits_by_file.keys() | allowed.keys()):
        hits = bin_hits_by_file.get(path, [])
        cap = allowed.get(path, 0)
        if len(hits) > cap:
            for line, call in hits:
                failures.append(
                    f"{path}:{line}: writes a fixture executable with {call}, "
                    "which follows a symlink to the real tool; use support::write_executable(path, body)"
                )
        elif len(hits) < cap:
            action = f"lower the count to {len(hits)}" if hits else "remove the row"
            failures.append(f"{TEST_BIN_WRITES}: {path} has {len(hits)} bin/ writes, allowlist {cap}; {action}")
    return failures


def run(ws, root):
    return test_executable_write_failures(root) + test_raw_exec_mode_failures(root), []
