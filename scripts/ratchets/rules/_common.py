import os
import re
import subprocess

LAYERS = ("utility", "infrastructure", "application", "interface")
LAYER_MARK = re.compile(r"^//\s*layer:\s*(\S*)\s*$", re.M)
NAMESPACES = "scripts/ratchets/namespaces.tsv"
ARCHITECTURE = "docs/architecture.md"
SRC_TOP_LEVEL = "scripts/ratchets/src-top-level.tsv"
STRING_ERRORS = "scripts/ratchets/string-errors.tsv"
ROLES = ("adapter", "feature", "module")
ROLE_MARK = re.compile(r"^//\s*role:\s*(\S*)\s*$", re.M)
MAX_DEPTH = 3


class RatchetError(Exception):
    """A baseline or source the checker can't read; exit status 2."""



_TOKEN = re.compile(r"//|/\*|b?r#*\"|b?\"|b?'")
_RAW = re.compile(r"b?r(#*)\"")
_GIT_LITERAL = re.compile(r'"git"|r(#*)"git"\1')
_GIT_MARK = "\x02"
_HOST_MARK = "\x03"
_PATCH_MARK = "\x04"
_PATCH_DIRECTIVE = re.compile(r'b?(?:r#*)?"\*\*\* (?:Begin Patch|End Patch|End of File|(?:Add|Update|Delete) File:|Move to:)')
_HOST_LITERAL = re.compile(
    r'(?:b?r(?P<hashes>#*)|b?)"(?:claude-code|codex|cursor|gemini(?:-cli)?|antigravity|hermes)\.?"'
    r'(?(hashes)(?P=hashes))'
)
_HOST_IDENTITY = re.compile(
    _HOST_MARK + r"|\b[A-Z]\w*\s*::\s*(?:ClaudeCode|Codex|Cursor|Gemini|Antigravity|Hermes)\b"
    r"|\bVendor\s*::\s*[\{*]"
    r"|\b(?:CLAUDE_CODE|CODEX|CURSOR|GEMINI|ANTIGRAVITY|HERMES)_(?:HOST|SOURCE)\b"
    r"|\b(?:claude_code|codex|cursor|antigravity|hermes)\s*::\s*SOURCE\b"
)
_CHAR = re.compile(r"b?'(?:\\.[^']*|[^\\'])'")


def _blank(text):
    return "".join(c if c == "\n" else " " for c in text)


def _block_comment_end(src, i):
    """The offset after the nested `/* */` comment starting at i."""
    depth, j, n = 1, i + 2, len(src)
    while j < n and depth:
        if src.startswith("/*", j):
            depth, j = depth + 1, j + 2
        elif src.startswith("*/", j):
            depth, j = depth - 1, j + 2
        else:
            j += 1
    return j


def strip(src, mark=False, keep_git=False, keep_hosts=False, keep_patch=False):
    """Blank comments, strings and character literals, keeping every offset.

    With mark, a string literal keeps a closing `"` and a comment becomes `\\x01`s,
    so an index can see its operand and tell a comment from spacing.
    """
    out, i, n = [], 0, len(src)
    while i < n:
        m = _TOKEN.search(src, i)
        if not m:
            out.append(src[i:])
            break
        out.append(src[i : m.start()])
        i, tok = m.start(), m.group()
        if tok == "//":
            j = src.find("\n", i)
            j = n if j < 0 else j
        elif tok == "/*":
            j = _block_comment_end(src, i)
        elif tok.endswith("'"):
            c = _CHAR.match(src, i)
            if not c:
                out.append(src[i : m.end()])
                i = m.end()
                continue
            j = c.end()
        elif "r" in tok:
            close = '"' + _RAW.match(src, i).group(1)
            j = src.find(close, m.end())
            j = n if j < 0 else j + len(close)
        else:
            j = m.end()
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            j = min(j + 1, n)
        blank = _blank(src[i:j])
        if keep_git and tok.endswith('"') and _GIT_LITERAL.fullmatch(src, i, j):
            blank = _GIT_MARK + blank[1:]
        elif keep_hosts and tok.endswith('"') and _HOST_LITERAL.fullmatch(src, i, j):
            blank = _HOST_MARK + blank[1:]
        elif keep_patch and tok.endswith('"') and _PATCH_DIRECTIVE.match(src, i, j):
            blank = _PATCH_MARK + blank[1:]
        elif mark and tok.endswith('"') and blank.endswith(" "):
            blank = blank[:-1] + '"'
        elif mark and tok in ("//", "/*"):
            blank = blank.replace(" ", "\x01")
        out.append(blank)
        i = j
    return "".join(out)


def _block_end(s, i):
    """Offset of the `{` or `;` ending the item header at i, outside brackets."""
    depth = 0
    for j in range(i, len(s)):
        c = s[j]
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        elif depth == 0 and c in "{;":
            return j
    return None


def _matching_brace(s, i):
    depth = 0
    for j in range(i, len(s)):
        if s[j] == "{":
            depth += 1
        elif s[j] == "}":
            depth -= 1
            if depth == 0:
                return j
    return len(s) - 1


_TEST_ATTR = re.compile(r"^[ \t]*#\[cfg\((?:test|all\(\s*test\b[^\]]*)\)\]", re.M)
_MORE_ATTRS = re.compile(r"(?:\s|#\[[^\]]*\])*")
_ITEM = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern)\s+)*"
    r"(mod\s+(\w+)\s*;|mod|fn|impl|struct|enum|trait|const|static|type|use|\w+!)"
)
_FN = re.compile(
    r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern)\s+)*fn\s+(\w+)",
    re.M,
)
_STRUCT = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)\b", re.M)
_PUB_FIELD = re.compile(r"^[ \t]*pub\s+(?:r#)?\w+\s*:", re.M)
_PUB = re.compile(
    r"^\s*pub\s+(?:(?:const|async|unsafe|extern)\s+)*"
    r"(?:fn|struct|enum|trait|type|const|static|mod|union)\b"
)
# A `[` right after an operand: rustfmt puts a space or `<`, `&`, `(` before an
# array type, literal or slice pattern, and `!` before a macro's. A `"` ends a
# string literal and a `\x01` a comment (see strip's mark); rustfmt keeps a comment
# between an operand and its `[`, so the operand is matched across one.
_RESULT = re.compile(r"->\s*(?:\w+::)*Result\s*<")
_STR_ID = re.compile(r"(?<!\w)(?:workspace_id|session_id)\s*:\s*&\s*(?:'\w+\s+)?str\b")
_SUPPRESSION = re.compile(r"#\s*!?\s*\[\s*(allow|expect|cfg_attr)\s*\(")
_CFG_ATTR_ITEM = re.compile(r"\s*(allow|expect|cfg_attr)\s*\(")
# One run of spacing and comment, so a long comment is read once, not backtracked over;
# `indexing` drops a run with no comment in it.
_INDEX = re.compile(r"(\w+|[)\]?\"])([\s\x01]*)\[")
# Keywords that start an array, slice type or slice pattern after a comment. A raw
# identifier such as `r#match` is an operand, so `indexing` checks for its `r#`.
_NOT_OPERAND = {
    "break", "const", "for", "if", "in", "let", "match", "mut", "return", "where", "while",
}


def _cfg_attr_suppression_offsets(s, open_paren, test_only=False):
    """Byte offsets of production `allow`/`expect` attributes inside a `cfg_attr(...)`,
    or with TEST_ONLY those of a `cfg_attr(test, ...)`."""
    depth, items, start = 0, [], open_paren + 1
    for j in range(open_paren, len(s)):
        c = s[j]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                items.append((start, j))
                break
        elif c == "," and depth == 1:
            items.append((start, j))
            start = j + 1
    if len(items) < 2 or (s[items[0][0] : items[0][1]].strip() == "test") != test_only:
        return []
    offsets = []
    for a, b in items[1:]:
        m = _CFG_ATTR_ITEM.match(s, a, b)
        if not m:
            continue
        if m.group(1) == "cfg_attr":
            offsets.extend(_cfg_attr_suppression_offsets(s, m.end() - 1))
        else:
            offsets.append(m.start(1))
    return offsets


def _suppression_offsets(s):
    """Offsets of the `allow` and `expect` attributes of S, once per attribute."""
    offsets = []
    for m in _SUPPRESSION.finditer(s):
        if m.group(1) == "cfg_attr":
            offsets.extend(_cfg_attr_suppression_offsets(s, m.end() - 1))
        else:
            offsets.append(m.start())
    return offsets


def _test_cfg_attr_offsets(s):
    """Offsets of the `allow` and `expect` attributes inside each `cfg_attr(test, ...)` of S."""
    return [off for m in _SUPPRESSION.finditer(s) if m.group(1) == "cfg_attr"
            for off in _cfg_attr_suppression_offsets(s, m.end() - 1, test_only=True)]


def _is_attribute_end(s, i):
    """Whether the `]` at i closes an attribute `#[...]` or `#![...]`."""
    depth = 0
    for j in range(i, -1, -1):
        depth += {"]": 1, "[": -1}.get(s[j], 0)
        if not depth:
            k = _before_gap(s, j - 1)
            if k >= 0 and s[k] == "!":
                k = _before_gap(s, k - 1)
            return k >= 0 and s[k] == "#"
    return False


def _before_gap(s, k):
    """The offset of the last character at or before k that is not spacing or a marked comment."""
    while k >= 0 and (s[k].isspace() or s[k] == "\x01"):
        k -= 1
    return k


def _not_operand(s, m):
    """Whether the word or `]` matched by _INDEX starts what follows, not indexes it."""
    word, at = m.group(1), m.start()
    if word == "]":
        return _is_attribute_end(s, at)
    if s[at - 1 : at] == "'":
        return True
    return word in _NOT_OPERAND and not (at >= 2 and s.startswith("r#", at - 2))


class Source:
    """One Rust file reduced to its production code."""

    def __init__(self, text):
        self.api_text = strip(text, keep_git=True)
        self.stripped = self.api_text.replace(_GIT_MARK, " ")
        self.lines = self.stripped.split("\n")
        if text.endswith("\n"):
            self.lines.pop()
        self.test_modules = []
        self.test_module_dirs = []
        self.test_path_attrs = []
        self.excluded = set()
        self._indexing = None
        starts = [0]
        for line in self.lines:
            starts.append(starts[-1] + len(line) + 1)
        self._starts = starts
        s = self.stripped
        scopes = None
        for attr in _TEST_ATTR.finditer(s):
            at = _MORE_ATTRS.match(s, attr.end()).end()
            item = _ITEM.match(s, at)
            if not item:
                continue
            module = _INLINE_MOD.match(s, item.start(1))
            if item.group(2) or module:
                if scopes is None:
                    scopes = _inline_scopes(s)
                scope = [name for start, end, name in scopes if start < at < end]
                name = "/".join([*scope, item.group(2) or module.group(1)])
                path = re.search(r'#\[path\s*=\s*"([^"]+)"\]', text[attr.end():at])
                if item.group(2) and path:
                    self.test_path_attrs.append((scope, path.group(1)))
                else:
                    self.test_module_dirs.append(name)
                    if item.group(2):
                        self.test_modules.append(name)
            if item.group(2):
                end = item.end()
            else:
                end = _block_end(s, at)
                if end is None:
                    continue
                if s[end] == "{":
                    end = _matching_brace(s, end)
            self.excluded.update(range(self._line(attr.start()), self._line(end) + 1))
        self.text = self._production(self.lines)
        self.raw = self._production(text.split("\n"))
        self._marked = self._production(strip(text, mark=True).split("\n"))

    def _production(self, lines):
        return "\n".join("" if i in self.excluded else line for i, line in enumerate(lines))

    def _line(self, offset):
        """0-based line of a byte offset."""
        return self.stripped.count("\n", 0, offset)

    def production_lines(self):
        return len(self.lines) - len(self.excluded)

    def functions(self):
        """{name: longest production length in lines} for every fn with a body."""
        s, out = self.stripped, {}
        for m in _FN.finditer(s):
            start = self._line(m.start())
            if start in self.excluded:
                continue
            body = _block_end(s, m.end())
            if body is None or s[body] != "{":
                continue
            length = self._line(_matching_brace(s, body)) - start + 1
            out[m.group(1)] = max(out.get(m.group(1), 0), length)
        return out

    def pub_items(self):
        return sum(1 for line in self.text.split("\n") if _PUB.match(line))

    def pub_fields(self, name):
        """The number of `pub` fields of production `struct NAME`, or None if there is none."""
        s = self.text
        for m in _STRUCT.finditer(s):
            end = _block_end(s, m.end())
            if m.group(1) == name and end is not None and s[end] == "{":
                return len(_PUB_FIELD.findall(s, end, _matching_brace(s, end)))
        return None

    def indexing(self):
        """(index, slice): `x[i]` and `x[a..b]` expressions, which can panic."""
        if self._indexing is not None:
            return self._indexing
        counts, s = [0, 0], self._marked
        for m in _INDEX.finditer(s):
            if (m.group(2) and "\x01" not in m.group(2)) or _not_operand(s, m):
                continue
            depth, j = 0, m.end()
            while j < len(s) and (depth or s[j] != "]"):
                depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(s[j], 0)
                if not depth and s.startswith("..", j):
                    counts[1] += 1
                    break
                j += 1
            else:
                counts[0] += 1
        self._indexing = tuple(counts)
        return self._indexing

    def string_errors(self):
        """Production fn and closure return types `-> Result<T, String>`."""
        count, s = 0, self.text
        for m in _RESULT.finditer(s):
            depth, j, comma = 0, m.end(), None
            while j < len(s):
                if s.startswith("->", j):
                    j += 2
                    continue
                c = s[j]
                if c in "<([":
                    depth += 1
                elif c in ">)]":
                    if not depth:
                        break
                    depth -= 1
                elif c == "," and not depth:
                    comma = j
                j += 1
            if comma is not None and s[comma + 1 : j].strip() == "String":
                count += 1
        return count

    def str_ids(self):
        """Production fn signatures with a `workspace_id: &str` or `session_id: &str` parameter."""
        count, s = 0, self.text
        for m in _FN.finditer(s):
            start = s.find("(", m.end())
            if start < 0:
                continue
            depth, j = 0, start
            while j < len(s):
                depth += {"(": 1, ")": -1}.get(s[j], 0)
                if not depth:
                    break
                j += 1
            if _STR_ID.search(s, start, j):
                count += 1
        return count

    def suppression_lines(self):
        """1-based line numbers of production `allow` and `expect` attributes (once per attribute)."""
        return [self.text.count("\n", 0, off) + 1 for off in _suppression_offsets(self.text)]

    def test_suppression_lines(self):
        """1-based line numbers of `allow` and `expect` attributes inside `#[cfg(test)]` items
        or a `cfg_attr(test, ...)`."""
        lines = (self._line(off) for off in _suppression_offsets(self.stripped))
        cfg_test = (self._line(off) for off in _test_cfg_attr_offsets(self.stripped))
        return sorted([n + 1 for n in lines if n in self.excluded] + [n + 1 for n in cfg_test])

    def suppressions(self):
        """Production `allow` and `expect` attributes, including non-`test` `cfg_attr` forms."""
        return len(self.suppression_lines())

    def count(self, metric):
        """The production number a crate-wide ratchet sums: pub, index or slice."""
        if metric == "pub":
            return self.pub_items()
        return self.indexing()[("index", "slice").index(metric)]




def _crate_name(manifest):
    with open(manifest, encoding="utf-8") as f:
        m = re.search(r'^\[package\][^\[]*?^name\s*=\s*"([^"]+)"', f.read(), re.M | re.S)
    if not m:
        raise RatchetError(f"{manifest}: no [package] name; the checker needs one per crate")
    return m.group(1)


class Workspace:
    """Measured files of ROOT: src/ (the `langspan` crate) and crates/*/src/."""

    def __init__(self, root):
        self.root = root
        self.crate_of = {}
        self.sources = {}
        crates = os.path.join(root, "crates")
        dirs = [""] + sorted(
            "crates/" + d
            for d in (os.listdir(crates) if os.path.isdir(crates) else ())
            if os.path.isfile(os.path.join(crates, d, "Cargo.toml"))
        )
        self.root_crate = _crate_name(os.path.join(root, "Cargo.toml"))
        self.paths = []
        self.roles = {}
        tests = set()
        test_dirs = set()
        for d in dirs:
            crate = _crate_name(os.path.join(root, d, "Cargo.toml"))
            src = os.path.join(d, "src")
            for here, subdirs, files in os.walk(os.path.join(root, src)):
                subdirs.sort()
                for f in sorted(files):
                    if not f.endswith(".rs"):
                        continue
                    path = os.path.relpath(os.path.join(here, f), root).replace(os.sep, "/")
                    with open(os.path.join(root, path), encoding="utf-8") as fh:
                        text = fh.read()
                    source = Source(text)
                    if crate == self.root_crate:
                        self.paths.append(path)
                        self._role_mark(path, text)
                    self.sources[path] = source
                    self.crate_of[path] = crate
                    parent = path[:-3] if f not in ("lib.rs", "main.rs", "mod.rs") else os.path.dirname(path)
                    for scope, name in source.test_path_attrs:
                        base = parent if scope else os.path.dirname(path)
                        tests.add(os.path.normpath(os.path.join(base, *scope, name)))
                    test_dirs.update(f"{parent}/{name}/" for name in source.test_module_dirs)
                    for name in source.test_modules:
                        tests.update({f"{parent}/{name}.rs", f"{parent}/{name}/mod.rs"})
        test_dir_prefixes = tuple(test_dirs)
        self.test_sources = {}
        for path in list(self.sources):
            if path in tests or path.startswith(test_dir_prefixes):
                self.test_sources[path] = self.sources.pop(path)
                self.crate_of.pop(path, None)
        self.ns = load_namespaces(root)
        self.roles.update(self.ns.roles if self.ns else {})
        self.modules = {_module_path(p)[0] for p in self.sources if self._in_src(p) and _module_path(p)}
        lib = self.sources.get("src/lib.rs")
        self.aliases = {}
        for m in _ALIAS.finditer(lib.text if lib else ""):
            segs = m.group(1).split("::")
            if segs[0] in self.modules:
                self.aliases[m.group(2) or segs[-1]] = segs
        self.used = set()
        self._edges, self._layers = None, {}

    def _in_src(self, path):
        return self.crate_of.get(path) == self.root_crate and path.startswith("src/")

    def _role_mark(self, path, text):
        m = ROLE_MARK.search(text)
        if not m:
            return
        parts = _module_path(path)
        if not (2 <= len(parts) <= MAX_DEPTH) or m.group(1) not in ROLES:
            raise RatchetError(
                f"{path}: a `// role:` marker is `adapter` or `feature`, in "
                f"src/<namespace>/<file>.rs or src/<namespace>/<sub>/<file>.rs; got {m.group(1)!r}"
            )
        self.roles["::".join(parts)] = m.group(1)

    def _node(self, segs):
        """The node a module path belongs to: the deepest role ancestor, else its namespace."""
        if not segs or segs[0] not in self.modules:
            return None
        for n in range(min(len(segs), MAX_DEPTH), 1, -1):
            candidate = "::".join(segs[:n])
            if candidate in self.roles:
                return candidate
        return segs[0]

    def resolve(self, segs, use=True):
        """The node of a crate path, through lib.rs's compatibility aliases."""
        if segs and segs[0] in self.aliases:
            self.used.update([segs[0]] if use else [])
            segs = self.aliases[segs[0]] + list(segs[1:])
        return self._node(segs)

    def module_of(self, path):
        return self._node(_module_path(path)) if self._in_src(path) else None

    def module_root(self, module):
        base = "src/" + module.replace("::", "/")
        for path in (base + ".rs", base + "/mod.rs"):
            if path in self.sources:
                return path
        return None

    def edges(self):
        """{node: set of nodes it names}, from crate, super, self and child-module
        paths (`crate::` and `langspan::` only in main)."""
        if self._edges is not None:
            return self._edges
        edges = {n: set() for n in self.modules | set(self.roles)}
        for path, source in self.sources.items():
            node = self.module_of(path)
            if not node:
                continue
            if node == "main":
                paths = named_paths(source.text, None, (), ("crate", "langspan"), limit=MAX_DEPTH)
            else:
                paths = named_paths(
                    source.text, _module_path(path), _CHILD.findall(source.text), limit=MAX_DEPTH
                )
            for segs in paths:
                target = self.resolve(segs)
                if target and target != node:
                    edges[node].add(target)
        self._edges = edges
        return edges

    def layer(self, module):
        """A namespace's layer: its namespaces.tsv row, else its `// layer:` marker."""
        if self.ns and self.ns.layer.get(module):
            return self.ns.layer[module]
        if module in self._layers:
            return self._layers[module]
        path = self.module_root(module)
        with open(os.path.join(self.root, path), encoding="utf-8") as f:
            m = LAYER_MARK.search(f.read())
        if m and m.group(1) not in LAYERS:
            raise RatchetError(
                f"{path}: unknown layer {m.group(1)!r} in its `// layer:` marker; "
                f"use one of {', '.join(LAYERS)}"
            )
        self._layers[module] = m.group(1) if m else None
        return self._layers[module]

    def _reason(self, a, b, component):
        """Why the edge a -> b is debt, or None."""
        pa, pb = a.split("::")[0], b.split("::")[0]
        la, lb = self.layer(pa), self.layer(pb)
        na = a if self.roles.get(a) == "module" else pa
        nb = b if self.roles.get(b) == "module" else pb
        if component[a] == component[b]:
            return "cycle"
        if a == "graph::index_file" and lb == "infrastructure":
            return "index format boundary (keep storage and adapter calls in the caller)"
        if (a == "hook" and pb in {"adopt", "commit", "formatter", "journal", "lines", "ownership"}
                and b != "ownership::worktree"):
            return "ownership boundary (use ownership::worktree)"
        if a == "hook" and pb in {"briefing", "recent", "since", "trail"} and b != "briefing::context":
            return "briefing boundary (use briefing::context)"
        if (pa == "ownership" and a != "ownership::worktree"
                and (pb in {"formatter", "lines"} or nb in {"ownership::formatter", "ownership::lines"})):
            return "ownership boundary (use ownership::worktree)"
        if a in {"formatter", "ownership::formatter"} and pb == "ownership" and b != "ownership::rewrite_hold":
            return "ownership boundary (request the hold through ownership::rewrite_hold)"
        if pa == "hook" and self.roles.get(a) == "adapter" and b not in {
            "hook", "hook_workspace", "hosts", "regions", "ids", "text", "fs",
        }:
            return "hook adapter (use the hook port or the host catalog)"
        if la and lb and LAYERS.index(la) < LAYERS.index(lb):
            return f"outward ({la} -> {lb})"
        if pa == pb and self.roles.get(b) == "adapter" and self.roles.get(a) != "adapter":
            return f"adapter (a pipeline may not name {b})"
        if not self.ns or na == nb:
            return None
        for target in (nb, pb):
            if target in self.ns.only and na not in self.ns.only[target]:
                return f"only-list ({target} is imported only from {', '.join(sorted(self.ns.only[target]))})"
        target = b if b in self.ns.allow else nb
        if la and la == lb and na not in self.ns.allow.get(target, ()):
            return f"same-layer ({la}, no `allow {na} {target}` row)"
        return None

    def debt(self):
        """{node: {target: reason}} for edges that break namespaces.tsv or the layers."""
        edges = self.edges()
        component = _components(edges)
        for module in sorted(self.modules):
            self.layer(module)
        out = {}
        for a, targets in edges.items():
            for b in targets:
                reason = self._reason(a, b, component)
                if reason:
                    out.setdefault(a, {})[b] = reason
        return out

    def layout(self):
        """Failures of the layout: depth, top-level files and unused aliases."""
        failures, tops = [], {}
        host_counts = load_crate_rows(self.root, "scripts/ratchets/hook-identities.tsv")
        patch_counts = load_crate_rows(self.root, "scripts/ratchets/patch-directives.tsv")
        for path in self.paths:
            parts = path.split("/")
            if len(parts) > MAX_DEPTH + 1:
                failures.append(f"{path}: deeper than src/<namespace>/<sub>/<file>.rs; "
                                f"move it up into {'/'.join(parts[:MAX_DEPTH])}/")
            name = parts[1][:-3] if len(parts) == 2 else parts[1]
            if name not in ("lib", "main"):
                tops.setdefault(name, self.module_root(name) or path)
        src_dir = os.path.join(self.root, "src")
        if os.path.isdir(src_dir):
            for entry in sorted(os.listdir(src_dir)):
                if not entry.startswith(".") and os.path.isdir(os.path.join(src_dir, entry)):
                    tops.setdefault(entry, f"src/{entry}")
        failures += src_top_level_failures(self, tops)
        if self.ns:
            for name in sorted(set(tops) - set(self.ns.layer)):
                failures.append(
                    f"{tops[name]}: {name} is not a namespace in {NAMESPACES}; move it into a "
                    "namespace (git mv, with a re-export in lib.rs's compatibility block) or "
                    f"add a `namespace {name} LAYER` row"
                )
            for name in sorted(set(self.ns.layer) - set(tops)):
                failures.append(f"{NAMESPACES}: namespace {name} has no src/{name}.rs or "
                                f"src/{name}/mod.rs; delete its rows")
            mapped = load_module_map(self.root)
            for name in sorted(set(tops) & set(self.ns.layer)) if mapped else ():
                listed, layer = mapped[0].get(name) or mapped[1].get(name), self.ns.layer[name]
                if not listed or (layer and listed != layer):
                    failures.append(
                        f"{tops[name]}: {ARCHITECTURE}'s module map doesn't place {name}"
                        f"{' in the ' + layer + ' layer' if layer else ''}; move it into a namespace "
                        "the table lists, or add it to the table"
                    )
            for role in sorted(r for r in self.ns.roles if not self.module_root(r)):
                failures.append(f"{NAMESPACES}: role {role} has no src/{role.replace('::', '/')}.rs; "
                                "delete its row")
        for path in self.paths:
            with open(os.path.join(self.root, path), encoding="utf-8") as fh:
                raw = fh.read()
                text = strip(raw)
            module = _module_path(path)
            if module[:1] == ["hook"] and path in self.sources and self.roles.get(self.module_of(path)) == "adapter":
                marked = self.sources[path]._production(strip(raw, keep_patch=True).split("\n"))
                if marked.count(_PATCH_MARK) > patch_counts.get(path, 0):
                    sites = ", ".join(str(i) for i, line in enumerate(marked.split("\n"), 1) if _PATCH_MARK in line)
                    failures.append(f"{path}:{sites}: parse patch text through crate::regions::patch")
            if module[:1] == ["hook"] and path in self.sources and self.roles.get(self.module_of(path)) != "adapter":
                source = self.sources[path]
                marked = source._production(strip(raw, keep_hosts=True).split("\n"))
                lines = [marked.count("\n", 0, m.start()) + 1 for m in _HOST_IDENTITY.finditer(marked)]
                if len(lines) > host_counts.get(path, 0):
                    sites = ", ".join(str(line) for line in lines)
                    failures.append(f"{path}:{sites}: get host identity from the host catalog; "
                                    "interpret host-specific events in the adapter")
            if module and module[0] == "swarm" and re.search(r"\.\s*exec\s*\(", text):
                failures.append(f"{path}: move interactive exec to the tmux adapter")
            if path in ("src/cli/swarm.rs", "src/cli/setup/native.rs", "src/cli/live/swarm.rs"):
                if any(p[0] == "tmux" for p in named_paths(text, module, (), ("crate", "langspan"))):
                    failures.append(f"{path}: request terminal handoff through swarm")
            if module and module[0] == "hook" and re.search(
                r"\b(SwarmGet|ObserveSwarm|SwarmMemberState|SwarmMemberRebound)\b", text
            ):
                failures.append(f"{path}: report member and pane through SwarmAttach")
            if module == ["main"]:
                paths = named_paths(text, None, (), ("crate", "langspan"), limit=MAX_DEPTH)
            else:
                children = _CHILD.findall(text) + ([] if module else list(self.aliases))
                paths = named_paths(text, module, children, limit=MAX_DEPTH)
            for segs in paths:
                self.resolve(segs)
        for here, _, files in os.walk(os.path.join(self.root, "tests")):
            for f in (f for f in files if f.endswith(".rs")):
                with open(os.path.join(here, f), encoding="utf-8") as fh:
                    for segs in named_paths(strip(fh.read()), None, (), ("langspan",), limit=MAX_DEPTH):
                        self.resolve(segs)
        for name in sorted(set(self.aliases) - self.used):
            failures.append(f"src/lib.rs: compatibility alias {name} "
                            f"({'::'.join(self.aliases[name])}) has no users; delete it")
        return failures


def _module_path(path):
    """The module path of a file under src/: src/a/b.rs and src/a/b/mod.rs are a::b."""
    parts = path[len("src/") : -len(".rs")].split("/")
    if parts[-1] == "mod":
        parts.pop()
    return [] if parts == ["lib"] else parts


_ALIAS = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?use\s+(\w+(?:::\w+)+)(?:\s+as\s+(\w+))?\s*;", re.M)
_CHILD = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;", re.M)
_INLINE_MOD = re.compile(r"\bmod\s+(\w+)\s*\{")
_PATH_HEAD = re.compile(r"(?<![\w:])\$?(\w+)\s*::\s*")
_WORD = re.compile(r"(\w+)\s*")
_RENAME = re.compile(r"as\s+\w+\s*")
_SPACE = re.compile(r"\s*")
_SEPARATOR = re.compile(r"[\s,]*")


def _use_tree(text, i):
    """([segments...] for each path of the use tree at i, the offset after it)."""
    i = _SPACE.match(text, i).end()
    if text.startswith("{", i):
        out, i = [], i + 1
        while i < len(text) and not text.startswith("}", i):
            sub, j = _use_tree(text, i)
            out += sub
            i = _SEPARATOR.match(text, max(j, i + 1)).end()
        return out, i + 1
    m = _WORD.match(text, i)
    if not m:
        return [[]], i
    if text.startswith("::", m.end()):
        subs, i = _use_tree(text, m.end() + 2)
        return [[m.group(1)] + s for s in subs], i
    rename = _RENAME.match(text, m.end())
    return [[m.group(1)]], rename.end() if rename else m.end()


def _inline_scopes(text):
    return [(m.end() - 1, _matching_brace(text, m.end() - 1), m.group(1))
            for m in _INLINE_MOD.finditer(text)]


def named_paths(text, module_path, children, prefixes=("crate",), limit=2):
    """The first `limit` segments of each crate-absolute module path text names.

    A path starts at one of prefixes or, with a module_path, at `super`, `self`
    or (outside an inline module) one of the file's child modules. `super` and
    `self` start from the inline `mod name { ... }` blocks around them. A `self`
    in a group names its parent.
    """
    consumed = 0
    scopes = _inline_scopes(text)
    for m in _PATH_HEAD.finditer(text):
        head = m.group(1)
        if m.start() < consumed:
            continue
        scope = [name for start, end, name in scopes if start < m.start() < end]
        if head in prefixes:
            out = []
        elif module_path is not None and (head in ("super", "self") or head in children and not scope):
            out = list(module_path) + scope + ([head] if head in children and not scope else [])
            out = out[:-1] if head == "super" else out
        else:
            continue
        trees, consumed = _use_tree(text, m.end())
        for segs in trees:
            path = list(out)
            for seg in segs:
                if seg == "super":
                    path = path[:-1]
                elif seg != "self":
                    path.append(seg)
            if path:
                yield tuple(path[:limit])


def _components(edges):
    """Strongly connected components (iterative Tarjan): {module: component id}."""
    index, low, stack, on, comp = {}, {}, [], set(), {}
    counter = 0
    for root in sorted(edges):
        if root in index:
            continue
        work = [(root, iter(sorted(edges[root])))]
        index[root] = low[root] = counter
        counter += 1
        stack.append(root)
        on.add(root)
        while work:
            v, it = work[-1]
            w = next(it, None)
            if w is not None:
                if w not in index:
                    index[w] = low[w] = counter
                    counter += 1
                    stack.append(w)
                    on.add(w)
                    work.append((w, iter(sorted(edges[w]))))
                elif w in on:
                    low[v] = min(low[v], index[w])
                continue
            work.pop()
            if work:
                low[work[-1][0]] = min(low[work[-1][0]], low[v])
            if low[v] == index[v]:
                while True:
                    w = stack.pop()
                    on.discard(w)
                    comp[w] = v
                    if w == v:
                        break
    return comp


class Namespaces:
    def __init__(self):
        self.layer, self.allow, self.only, self.roles = {}, {}, {}, {}


def parse_namespaces(text, where):
    """namespaces.tsv rows: `namespace NAME LAYER` (`-` for none yet), `allow FROM TO`
    (a same-layer edge), `only TARGET IMPORTER...` and `role NAMESPACE::FILE ROLE`."""
    ns, named, role_targets, module_names = Namespaces(), [], [], []
    for number, line in enumerate(text.split("\n"), 1):
        row, at = line.split(), f"{where}:{number}"
        if not row or row[0].startswith("#"):
            continue
        if row[0] == "namespace" and len(row) == 3:
            if row[2] not in (*LAYERS, "-"):
                raise RatchetError(f"{at}: unknown layer {row[2]!r}; use one of {', '.join(LAYERS)}, or -")
            ns.layer[row[1]] = None if row[2] == "-" else row[2]
        elif row[0] == "allow" and len(row) == 3:
            ns.allow.setdefault(row[2], set()).add(row[1])
            module_names.append((at, row[1]))
            (role_targets if "::" in row[2] else named).append((at, row[2]))
        elif row[0] == "only" and len(row) >= 3:
            ns.only[row[1]] = set(row[2:])
            module_names.extend((at, name) for name in row[1:])
        elif (
            row[0] == "role"
            and len(row) == 3
            and 1 <= row[1].count("::") < MAX_DEPTH
            and all(row[1].split("::"))
        ):
            if row[2] not in ROLES:
                raise RatchetError(f"{at}: unknown role {row[2]!r}; use one of {', '.join(ROLES)}")
            ns.roles[row[1]] = row[2]
            named.append((at, row[1].split("::")[0]))
        else:
            raise RatchetError(
                f"{at}: expected `namespace NAME LAYER`, `allow FROM TO`, `only TARGET "
                f"IMPORTER...` or `role NAMESPACE::FILE ROLE`; got {line!r}"
            )
    for at, name in module_names:
        if "::" not in name:
            named.append((at, name))
        elif ns.roles.get(name) != "module":
            raise RatchetError(f"{at}: {name} must have role module here; name a module or its namespace")
    for at, name in named:
        if name not in ns.layer and name != "main":
            raise RatchetError(f"{at}: {name} is not a namespace; add a `namespace {name} LAYER` row")
    for at, name in role_targets:
        if name not in ns.roles:
            raise RatchetError(f"{at}: {name} has no role; name a declared role or namespace")
    return ns


def load_module_map(root):
    """({namespace: layer}, {held name: layer}) from the table under docs/architecture.md's
    "### Module map": each row's Namespace cell, and the bare names in its Holds cell;
    None in a workspace without the document."""
    path = os.path.join(root, ARCHITECTURE)
    if not os.path.isfile(path):
        return None
    with open(path, encoding="utf-8") as f:
        section = f.read().partition("\n### Module map\n")[2]
    names, holds, layer, rows = {}, {}, None, False
    for line in section.split("\n"):
        if not line.startswith("|"):
            if rows:
                break
            continue
        rows = True
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        m = re.fullmatch(r"`(\w+)`", cells[1]) if len(cells) == 3 else None
        if not m:
            continue
        layer = cells[0] or layer
        names[m.group(1)] = layer
        for held in re.findall(r"`(\w+)`", cells[2]):
            holds.setdefault(held, layer)
    return names, holds


def load_namespaces(root):
    """The parsed namespaces.tsv, or None in a workspace without one."""
    path = os.path.join(root, NAMESPACES)
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as f:
        return parse_namespaces(f.read(), NAMESPACES)


def load_crate_rows(root, name=STRING_ERRORS):
    """{crate: N} from the rows `CRATE N` of NAME, a per-crate ceiling file."""
    path, out = os.path.join(root, name), {}
    if not os.path.exists(path):
        return out
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f.read().split("\n"), 1):
            row = line.split("\t")
            if not line.strip() or line.startswith("#"):
                continue
            if len(row) != 2 or not row[1].isdigit():
                raise RatchetError(f"{name}:{number}: expected `CRATE N`, tab-separated; got {line!r}")
            out[row[0]] = int(row[1])
    return out


def _is_owner(path, owners):
    return any(path.startswith(o) if o.endswith("/") else path == o for o in owners)


def _pattern_ratchet_failures(ws, pattern, owners, table, label, fix):
    rows = load_crate_rows(ws.root, table) if table else {}
    uses = {}
    for path, source in ws.sources.items():
        if _is_owner(path, owners):
            continue
        starts = pattern(source) if callable(pattern) else [m.start() for m in pattern.finditer(source.text)]
        lines = [source.text.count("\n", 0, at) + 1 for at in starts]
        if lines:
            uses[path] = lines
    failures = []
    for path in sorted(uses.keys() | rows.keys()):
        lines = uses.get(path, [])
        allowed = rows.get(path, 0)
        if len(lines) > allowed:
            sites = ", ".join(f"{path}:{line}" for line in lines)
            detail = (f"{label} count {len(lines)} exceeds allowlist {allowed}"
                      if table else f"forbidden {label}")
            failures.append(f"{sites}: {detail}. {fix}")
        elif len(lines) < allowed:
            action = f"lower the count to {len(lines)}" if lines else "remove the row (0 uses)"
            failures.append(f"{table}: {path} has fewer {label} uses ({len(lines)} < {allowed}); {action}")
    return failures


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


def src_top_level_failures(ws, tops):
    """Enforce shrink-only ceilings on src/ top-level modules and namespaces.tsv namespace rows."""
    caps = load_src_top_level_caps(ws.root)
    if caps is None:
        return []
    failures = []
    mod_count = len(tops)
    mod_cap = caps["src_top_level_modules"]
    if mod_count > mod_cap:
        failures.append(
            f"src/ has {mod_count} top-level modules, {mod_cap} allowed; put the new module "
            f"under its owning namespace ({ARCHITECTURE}), don't add a top-level one"
        )
    elif mod_count < mod_cap:
        failures.append(
            f"{SRC_TOP_LEVEL}: src/ has {mod_count} top-level modules, fewer than the {mod_cap} "
            f"allowed; lower src_top_level_modules to {mod_count}"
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
            failures.append(
                f"{SRC_TOP_LEVEL}: {NAMESPACES} has {ns_count} namespace rows, fewer than the "
                f"{ns_cap} allowed; lower namespace_rows to {ns_count}"
            )
    return failures


UNCOUNTED_DIRS = {"fixtures", "corpus", "vendor", "node_modules"}


def _git(root, *args):
    done = subprocess.run(["git", "-C", root, "-c", "core.quotePath=false", *args],
                          capture_output=True, text=True)
    return done.stdout if done.returncode == 0 else None


def _added_lines(root, base):
    """{path: {line}} added since BASE, through the work tree."""
    diff = _git(root, "diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", base, "--") or ""
    added, path = {}, None
    for line in diff.split("\n"):
        if line.startswith("+++ "):
            path = line[len("+++ b/"):] if line.startswith("+++ b/") else None
        elif line.startswith("@@") and path:
            m = re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line)
            first, count = int(m.group(1)), int(m.group(2) or 1)
            added.setdefault(path, set()).update(range(first, first + count))
    return added


def _new_comments(root, files):
    """PATH:LINE of counted lines added in the work tree, then since the upstream's merge base."""
    upstream = _git(root, "rev-parse", "--verify", "-q", "@{upstream}")
    base = upstream and _git(root, "merge-base", "HEAD", upstream.strip())
    out = []
    for since in ["HEAD"] + ([base.strip()] if base else []):
        added = _added_lines(root, since)
        out += [f"{p}:{n}" for p, lines in sorted(files.items()) for n in lines
                if n in added.get(p, ()) and f"{p}:{n}" not in out]
    return out
