import re
import types

from ._common import _SEPARATOR, _SPACE, _WORD, _block_end, _matching_brace, _pattern_ratchet_failures

_JSON_VALUE = re.compile(r"\bjson\s*!|\bserde_json\s*::\s*(?:json\s*!|to_(?:string|vec|writer)(?:_pretty)?\b"
                         r"|to_value\b|Value\b|Map\b)")
_USE_KEYWORD = re.compile(r"\buse\s+")
_USE_RENAME = re.compile(r"as\s+(\w+)\s*")
_FN_KEYWORD = re.compile(r"\bfn\s+\w+")
_SERDE_VALUE_PATHS = {("serde_json", "Value"), ("serde_json", "value", "Value")}
_SERDE_MODULES = {("serde_json",), ("serde_json", "value")}
_SERDE_WRITERS = {"to_string", "to_string_pretty", "to_vec", "to_vec_pretty", "to_value", "to_writer",
                  "to_writer_pretty"}
_LET = re.compile(r"\blet\s+(?:mut\s+)?(\w+)\s*(?::([^=;]*))?=(?!=)")
_TYPED = re.compile(r"\b(\w+)\s*:\s*&?\s*(?:'\w+\s+)?(?:mut\s+)?((?:\w+\s*::\s*)*\w+)\b(?!\s*(?:::|[(!]))")
_CHAIN = re.compile(r"\s*&?\s*(\w+)(?:\s*\.\s*(?:to_string|to_owned|clone)\s*\(\s*\))*\s*")
_FORMAT = re.compile(r"\s*format\s*!\s*\(")
_STDERR_HANDLE = r"(?:(?:std\s*::\s*)?io\s*::\s*)?stderr\s*\(\s*\)(?:\s*\.\s*lock\s*\(\s*\))?"
_STDERR_CALL = re.compile(r"\b(eprint(?:ln)?|write(?:ln)?)\s*!\s*\(|\b(Write)\s*::\s*write(?:_all|_fmt)?\s*\("
                          r"|\.\s*write(?:_all|_fmt)?\s*\(")
_JSON_LITERAL = re.compile(r'\{\{\s*\\?"level\\?"\s*:')
_CAPTURE = re.compile(r"\{(\w+)[:}]")
_JSON_LOGGER = re.compile(r"(?<![.\w])(?<!fn )(?:log_json|write_json_line|write_log_line|log_line)\s*\(")
_STDERR_MACRO = re.compile(r"\beprint(?:ln)?\s*!")
STDERR_JSON_FIX = ("Log a JSON record with crate::text::log_line::log_json (write_json_line for a given writer), "
                   "which writes the record and its newline in one write, so no reader sees a torn line (#1382)")


def _close_paren(s, i):
    """The index of the `)` closing the `(` at I, or len(s)."""
    depth = 0
    for j in range(i, len(s)):
        depth += {"(": 1, ")": -1}.get(s[j], 0)
        if depth == 0:
            return j
    return len(s)


def _statement_end(s, i):
    """The index of the `;` ending the statement that continues at I, or len(s)."""
    depth = 0
    for j in range(i, len(s)):
        c = s[j]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return j
        elif c == ";" and depth == 0:
            return j
    return len(s)


def _first_argument(s):
    depth = 0
    for j, c in enumerate(s):
        depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(c, 0)
        if c == "," and depth == 0:
            return s[:j], s[j + 1:]
    return s, ""


def _use_bindings(text, i, prefix=()):
    """([(path segments, local name or "*")] for the use tree at i, the offset after it)."""
    i = _SPACE.match(text, i).end()
    if text.startswith("{", i):
        out, i = [], i + 1
        while i < len(text) and not text.startswith("}", i):
            sub, j = _use_bindings(text, i, prefix)
            out += sub
            i = _SEPARATOR.match(text, max(j, i + 1)).end()
        return out, i + 1
    if text.startswith("*", i):
        return [(prefix, "*")], i + 1
    m = _WORD.match(text, i)
    if not m:
        return [], i
    if text.startswith("::", m.end()):
        return _use_bindings(text, m.end() + 2, prefix + (m.group(1),))
    rename = _USE_RENAME.match(text, m.end())
    return [(prefix + (m.group(1),), rename.group(1) if rename else m.group(1))], rename.end() if rename else m.end()


def _brace_spans(s):
    spans, stack = [], []
    for i, c in enumerate(s):
        if c == "{":
            stack.append(i)
        elif c == "}" and stack:
            spans.append((stack.pop(), i))
    return spans


def _innermost(spans, positions):
    """{position: the innermost of SPANS (nested or disjoint) around it, or None}."""
    out, stack, k, spans = {}, [], 0, sorted(spans)
    for pos in sorted(set(positions)):
        while k < len(spans) and spans[k][0] < pos:
            while stack and stack[-1][1] < spans[k][0]:
                stack.pop()
            stack.append(spans[k])
            k += 1
        while stack and stack[-1][1] < pos:
            stack.pop()
        out[pos] = stack[-1] if stack else None
    return out


class _UseScopes:
    """The paths that `use` declarations bind each name to, block by block; an explicit
    name shadows a glob and an inner block an outer one."""

    def __init__(self, s):
        self.blocks = {}
        uses = [m.end() for m in _USE_KEYWORD.finditer(s)]
        around = _innermost(_brace_spans(s), uses)
        for at in uses:
            names, globs = self.blocks.setdefault(around[at], ({}, {}))
            for path, local in _use_bindings(s, at)[0]:
                path = path[:-1] if path[-1:] == ("self",) else path
                if local == "*" and path == ("serde_json",):
                    globs.update({w: path + (w,) for w in _SERDE_WRITERS | {"Value"}})
                elif local not in ("*", "self", "_"):
                    names[local] = path
        self.bound = {n for names, globs in self.blocks.values() for n in (*names, *globs)}
        self.writers = sorted({n for names, globs in self.blocks.values() for n, p in (*names.items(), *globs.items())
                               if p[0] == "serde_json" and p[-1] in _SERDE_WRITERS})
        self.modules = sorted({n for names, _ in self.blocks.values() for n, p in names.items()
                               if p in _SERDE_MODULES})

    def through_modules(self, text, pos):
        """(serde_json path, whether it is called) for each path in TEXT that starts with an
        alias of serde_json or of its value module, such as `sj::to_string(` for `use serde_json as sj`."""
        for name in self.modules:
            for m in re.finditer(rf"(?<![.\w:]){name}\s*::\s*((?:\w+\s*::\s*)*\w+)(\s*\()?", text):
                module = self.resolve(name, pos)
                if module in _SERDE_MODULES:
                    yield module + tuple(re.split(r"\s*::\s*", m.group(1))), bool(m.group(2))

    def resolve(self, name, pos):
        if name not in self.bound:
            return None
        found, depth = None, -2
        for block, (names, globs) in self.blocks.items():
            start, end = block or (-1, float("inf"))
            if start < pos < end and start > depth and (name in names or name in globs):
                found, depth = names.get(name) or globs[name], start
        return found


def _stderr_json_sites(source):
    """Offsets of each write to stderr whose arguments hold a JSON value: a json! or serde_json
    serializer, a binding in the same function assigned from one, or a literal that is a JSON
    record (#1382)."""
    s, raw = source.text, source.raw
    calls = list(_STDERR_CALL.finditer(s))
    if not calls or "stderr" not in s and not _STDERR_MACRO.search(s):
        return []
    uses = _UseScopes(s)

    def serde_writer(name, pos):
        path = uses.resolve(name, pos)
        return path is not None and path[0] == "serde_json" and path[-1] in _SERDE_WRITERS

    def serde_value(type_path, pos):
        path = tuple(re.split(r"\s*::\s*", type_path))
        return (path in _SERDE_VALUE_PATHS or len(path) == 1 and uses.resolve(path[0], pos) in _SERDE_VALUE_PATHS
                or any(p in _SERDE_VALUE_PATHS for p, _ in uses.through_modules(type_path, pos)))

    def reaches_serde_json(text, pos):
        return (any(serde_writer(w, pos) for w in uses.writers if re.search(rf"(?<![.\w:]){w}\s*\(", text))
                or any(p in _SERDE_VALUE_PATHS or called and p[-1] in _SERDE_WRITERS
                       for p, called in uses.through_modules(text, pos)))

    fns = []
    for m in _FN_KEYWORD.finditer(s):
        body = _block_end(s, m.end())
        if body is not None and s[body] == "{":
            fns.append((m.start(), _matching_brace(s, body)))
    typed, lets = list(_TYPED.finditer(s)), list(_LET.finditer(s))
    scope = _innermost(fns, [m.start() for m in typed + lets + calls])
    values, fields = {}, set()
    for m in typed:
        if serde_value(m.group(2), m.start()):
            if scope[m.start()] is None:
                fields.add(m.group(1))
            else:
                values.setdefault(scope[m.start()], set()).add(m.group(1))

    def holds_json(start, end, pos):
        args, text = s[start:end], raw[start:end]
        known = values.get(scope.get(pos), set())
        return bool(_JSON_VALUE.search(args) or _JSON_LITERAL.search(text) or reaches_serde_json(args, pos)
                    or any(re.search(rf"\b{re.escape(v)}\b", args) for v in known)
                    or any(c in known for c in _CAPTURE.findall(text))
                    or any(re.search(rf"\.\s*{re.escape(f)}\b", args) for f in fields))

    handles = set()
    for m in lets:
        annotation = m.group(2) and _TYPED.match(f"{m.group(1)}:{m.group(2)}")
        if annotation and serde_value(annotation.group(2), m.start()):
            continue
        init = s[m.end():_statement_end(s, m.end())]
        known = values.setdefault(scope[m.start()], set())
        chain = _CHAIN.fullmatch(init)
        if re.fullmatch(r"\s*" + _STDERR_HANDLE + r"\s*", init):
            handles.add(m.group(1))
        elif (_JSON_VALUE.search(init) or reaches_serde_json(init, m.start()) or chain and chain.group(1) in known
              or _FORMAT.match(init) and holds_json(m.end(), m.end() + len(init), m.start())):
            known.add(m.group(1))
    handle = _STDERR_HANDLE + (rf"|\b(?:{'|'.join(sorted(handles))})\b" if handles else "")

    sites = []
    for m in calls:
        open_at = m.end() - 1
        close = _close_paren(s, open_at)
        if m.group(1) in ("eprint", "eprintln"):
            found = holds_json(open_at + 1, close, m.start())
        elif m.group(1) or m.group(2):
            first, _ = _first_argument(s[open_at + 1:close])
            found = (re.fullmatch(rf"\s*(?:&\s*mut\s+)?(?:{handle})\s*", first) is not None
                     and holds_json(open_at + 1 + len(first), close, m.start()))
        else:
            found = (re.search(rf"(?:{handle})\s*$", s[max(0, m.start() - 200):m.start()]) is not None
                     and holds_json(open_at + 1, close, m.start()))
        if found:
            sites.append(m.start())
    return sites


def stderr_json_failures(ws):
    """JSON on stderr only through crate::text::log_line, and no raw eprintln! beside it (#1382)."""
    json_loggers = types.SimpleNamespace(
        root=ws.root, sources={p: s for p, s in ws.sources.items() if _JSON_LOGGER.search(s.text)})
    return _pattern_ratchet_failures(
        ws, _stderr_json_sites, ("src/text/log_line.rs",), None, "eprintln! or stderr write of a JSON value",
        STDERR_JSON_FIX,
    ) + _pattern_ratchet_failures(
        json_loggers,
        _STDERR_MACRO,
        (),
        None,
        "raw eprintln! in a file that logs JSON",
        "This file logs JSON through crate::text::log_line, so its other stderr lines go there too: "
        "log_json for a record, log_text for a person's line, and in the binary the log_line wrapper of "
        "text::write_log_line (#1382)",
    )


def run(ws, root):
    return stderr_json_failures(ws), []
