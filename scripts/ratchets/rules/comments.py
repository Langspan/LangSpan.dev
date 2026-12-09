import io
import os
import re
import tokenize

from ._common import RatchetError, UNCOUNTED_DIRS, _block_comment_end, _git, _new_comments, load_crate_rows, strip

COMMENTS = "scripts/ratchets/comments.tsv"


COMMENT_KINDS = {".rs": "rs", ".js": "js", ".cjs": "js", ".mjs": "mjs", ".ts": "ts", ".tsx": "ts",
                 ".py": "py", ".sh": "sh", ".html": "html"}
COMMENT_KEYS = ("rs", "rs-doc", "js", "mjs", "ts", "py", "sh", "html")
UNCOUNTED_PREFIXES = ("docs/evidence/",)
COMMENT_FIX = (
    "LangSpan blocks comments (ADR 0064): say it in code instead: a clearer name, a type that "
    "makes the wrong state unrepresentable, a test that pins the behavior, or a check whose "
    "failure says what to do. Allowed: // SAFETY:, // layer: markers, license headers, tool directives with a reason, "
    "and the dashboard page's /*langspan:NAME*/ splice markers."
)
SPLICE_MARKERS = frozenset({
    "demo-scenes", "live-model", "live-view", "live-view-css", "moments-model", "moments-view",
    "moments-view-css", "replay-model", "replay-view", "replay-view-css", "value-model", "value-view",
    "value-view-css",
})
_SPLICE_MARKER = re.compile(r"/\*langspan:([a-z0-9][a-z0-9-]*)\*/")
_ALLOWED_COMMENT = re.compile(
    r"(?://|#|/\*)\s*(?:SPDX-License-Identifier:"
    r"|layer:\s*\S+\s*$"
    r"|INVARIANT:\s*\S"
    r"|eslint-disable(?:-next-line|-line)?\s.*?\s--\s*\S"
    r"|shellcheck\s+disable=\S+\s+#?\s*\S"
    r"|noqa:\s*[A-Z]+\d+(?:\s*,\s*[A-Z]+\d+)*\s+\S"
    r"|type:\s*ignore\[[^\]]+\])"
)
_SAFETY = re.compile(r"(?://|/\*)\s*SAFETY:")
_REGEX_AFTER_MARK = set("(,=:[!&|?{};+-*%<>~^")
_REGEX_AFTER_WORD = {"return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "yield", "await"}
_SCRIPT_ELEMENT = re.compile(r"<script(?=[\s/>])[^>]*>(.*?)(?:</script\s*>|\Z)", re.I | re.S)
_HEREDOC = re.compile(r"(?<!<)<<(?!<)(-?)\s*(['\"]?)([A-Za-z_]\w*)\2")


def _line_end(src, i):
    j = src.find("\n", i)
    return len(src) if j < 0 else j


def _rust_comments(src):
    """(start, end) of each comment; strip finds them, so text in a literal is not one."""
    marked, spans, i = strip(src, mark=True), [], 0
    while (i := marked.find("\x01", i)) >= 0:
        j = _block_comment_end(src, i) if src.startswith("/*", i) else _line_end(src, i)
        spans.append((i, j))
        i = j
    return spans


def _js_comments(src):
    """(start, end) of each comment, past quotes, template literals and `\\` escapes."""
    spans, i, n = [], 0, len(src)
    while i < n:
        c = src[i]
        if c == "\\":
            i += 2
        elif src.startswith("//", i):
            spans.append((i, _line_end(src, i)))
            i = spans[-1][1]
        elif src.startswith("/*", i):
            j = src.find("*/", i + 2)
            spans.append((i, n if j < 0 else j + 2))
            i = spans[-1][1]
        elif c in "'\"`":
            j = i + 1
            while j < n and src[j] != c:
                j += 2 if src[j] == "\\" else 1
            i = j + 1
        elif c == "/" and _starts_regex(src, i):
            i = _regex_end(src, i)
        else:
            i += 1
    return spans


def _starts_regex(src, i):
    """Whether the `/` at i starts a regex literal rather than dividing."""
    k = i - 1
    while k >= 0 and src[k].isspace():
        k -= 1
    if k < 0 or src[k] in _REGEX_AFTER_MARK:
        return True
    start = k
    while start >= 0 and (src[start].isalnum() or src[start] in "_$"):
        start -= 1
    return src[start + 1 : k + 1] in _REGEX_AFTER_WORD


def _regex_end(src, i):
    """The offset after the regex literal at i: a `/` inside `[...]` or after `\\` doesn't close it."""
    j, in_class = i + 1, False
    while j < len(src) and src[j] != "\n":
        c = src[j]
        if c == "\\":
            j += 1
        elif c == "[" or c == "]":
            in_class = c == "["
        elif c == "/" and not in_class:
            return j + 1
        j += 1
    return i + 1


def _html_comments(src):
    """(start, end) of each JavaScript comment inside the page's `<script>` elements."""
    return [(m.start(1) + a, m.start(1) + b)
            for m in _SCRIPT_ELEMENT.finditer(src) for a, b in _js_comments(m.group(1))]


def _sh_comments(src):
    """(start, end) of each comment, past quotes, `$#`, `${#x}` and here-document bodies."""
    spans, heredocs, i, n = [], [], 0, len(src)
    while i < n:
        c = src[i]
        if c == "\n" and heredocs:
            i += 1
            for tabs, word in heredocs:
                while i < n:
                    j = _line_end(src, i)
                    line, i = src[i:j], j + 1
                    if (line.lstrip("\t") if tabs else line) == word:
                        break
            heredocs = []
        elif c == "\\":
            i += 2
        elif c == "'":
            j = src.find("'", i + 1)
            i = n if j < 0 else j + 1
        elif c == '"':
            j = i + 1
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            i = j + 1
        elif c == "#" and (i == 0 or src[i - 1] in " \t\n;|&()"):
            spans.append((i, _line_end(src, i)))
            i = spans[-1][1]
        elif m := _HEREDOC.match(src, i):
            heredocs.append((m.group(1) == "-", m.group(3)))
            i = m.end()
        else:
            i += 1
    return spans


def _py_comments(src, path):
    starts = [0]
    for line in src.split("\n"):
        starts.append(starts[-1] + len(line) + 1)
    try:
        tokens = list(tokenize.generate_tokens(io.StringIO(src).readline))
    except (tokenize.TokenError, SyntaxError) as e:
        raise RatchetError(f"{path}: Python that tokenize can't read: {e}") from None
    out = []
    for t in tokens:
        if t.type == tokenize.COMMENT:
            start = starts[t.start[0] - 1] + t.start[1]
            out.append((start, start + len(t.string)))
    return out


def _rust_kind(text):
    doc = (text.startswith(("///", "//!")) and not text.startswith("////")) or (
        text.startswith(("/**", "/*!")) and not text.startswith(("/***", "/**/")))
    return "rs-doc" if doc else "rs"


def comment_lines(path, src):
    """[(line, kind)] of the counted comment lines of one file, 1-based and in order."""
    ext = os.path.splitext(path)[1]
    kind = COMMENT_KINDS[ext]
    spans = {"rs": _rust_comments, "py": lambda s: _py_comments(s, path), "sh": _sh_comments,
             "html": _html_comments}.get(kind, _js_comments)(src)
    counted, safety = {}, None
    for start, end in spans:
        text, first = src[start:end], src.count("\n", 0, start) + 1
        whole_line = not src[src.rfind("\n", 0, start) + 1 : start].strip()
        if _SAFETY.match(text):
            safety = first
        elif safety == first - 1 and whole_line and text.startswith("//") and _rust_kind(text) == "rs":
            safety = first
        else:
            safety = None
        if safety or (start == 0 and text.startswith("#!")) or _ALLOWED_COMMENT.match(text):
            continue
        marker = _SPLICE_MARKER.fullmatch(text) if kind == "html" else None
        if marker and marker.group(1) in SPLICE_MARKERS:
            continue
        what = _rust_kind(text) if kind == "rs" else kind
        for line in range(first, first + text.count("\n") + 1):
            counted.setdefault(line, what)
    return sorted(counted.items())


def counted_sources(root):
    """Tracked files whose comments count: no fixtures, corpora, vendored code or evidence."""
    listed = _git(root, "ls-files", "-z")
    if listed is None:
        raise RatchetError(f"{COMMENTS}: the comment ratchet lists tracked files with `git ls-files`, "
                           f"and {root} isn't a Git work tree")
    for path in sorted(p for p in listed.split("\0") if p):
        parts = path.split("/")
        if (os.path.splitext(path)[1] in COMMENT_KINDS and not UNCOUNTED_DIRS.intersection(parts[:-1])
                and not path.startswith(UNCOUNTED_PREFIXES) and os.path.isfile(os.path.join(root, path))):
            yield path


def comment_census(root):
    """{kind: {path: [line, ...]}} of every counted comment line."""
    census = {k: {} for k in COMMENT_KEYS}
    for path in counted_sources(root):
        with open(os.path.join(root, path), encoding="utf-8") as f:
            for line, kind in comment_lines(path, f.read()):
                census[kind].setdefault(path, []).append(line)
    return census


def comment_counts(root):
    return {k: sum(map(len, files.values())) for k, files in comment_census(root).items()}


def _comment_ceiling(root):
    """(failures, improvements) of each kind's comment lines against its row in COMMENTS."""
    if not os.path.exists(os.path.join(root, COMMENTS)):
        return [], []
    caps, census = load_crate_rows(root, COMMENTS), comment_census(root)
    failures, improvements = [], []
    for kind in COMMENT_KEYS:
        files, cap = census[kind], caps.get(kind, 0)
        actual = sum(map(len, files.values()))
        if actual > cap:
            new = _new_comments(root, files)
            top = sorted(files.items(), key=lambda f: (-len(f[1]), f[0]))[:3]
            where = (f" in {', '.join(new[:5])}" if new
                     else "; most are in " + ", ".join(f"{p} ({len(lines)})" for p, lines in top))
            failures.append(f"comments: {kind}: {actual} comment lines, cap {cap}; "
                            f"{actual - cap} new comment lines{where}. {COMMENT_FIX}")
        elif actual < cap:
            improvements.append(f"comments: {kind}: {actual} comment lines, cap {cap}; "
                                f"run `python3 -I -B scripts/ratchets.py --tighten {COMMENTS}`")
    return failures, improvements


def tighten_comments(root):
    """Lower each row of COMMENTS to its kind's current count, never raising one."""
    counts, full = comment_counts(root), os.path.join(root, COMMENTS)
    caps = load_crate_rows(root, COMMENTS)
    with open(full, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        kind = row.split("\t")[0]
        if row.strip() and not row.startswith("#"):
            rows[at] = f"{kind}\t{min(caps[kind], counts.get(kind, 0))}"
    with open(full, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


TIGHTEN = {COMMENTS: tighten_comments}

def run(ws, root):
    return _comment_ceiling(root)
