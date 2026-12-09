#!/usr/bin/env python3
"""Architecture ratchets: file size, function length, module dependencies,
public surface and unchecked indexing of the Rust workspace. See
docs/development-process.md#ratchets.

    python3 -I -B scripts/ratchets.py --check [ROOT]
    python3 -I -B scripts/ratchets.py --tighten FILE... [--root ROOT]
    python3 -I -B scripts/ratchets.py --record FILE... [--root ROOT]

Each measured file may have a baseline, scripts/ratchets/baseline/<file>.tsv,
with tab-separated rows: `lines N`, `pub N`, `index N`, `slice N` (the last
three summed per crate), `fn NAME N`, `fields STRUCT N` (the `pub` fields of
`struct STRUCT` in that file; a row is only ever added by hand) and, in a
module's root file of the
`langspan` crate, `edge MODULE`. In that crate each namespace of
scripts/ratchets/namespaces.tsv (a top-level module of src/), and each file with
a role, is a node; paths through `crate::`, `super::`, `self::`, child modules
and lib.rs's compatibility aliases name nodes, and an edge row may name a node
or an alias. An edge in a cycle, pointing outward, between namespaces of one
layer without an `allow` row, outside an `only` list or from a pipeline file to
an adapter beside it fails without an edge row; so does a top-level file that
isn't a namespace, one docs/architecture.md's module map table doesn't place
in its layer (as a namespace, or named in the Holds cell of a namespace of the
same layer while it waits to move), a file deeper than
src/<namespace>/<sub>/<file>.rs and an alias nothing uses. A crate's fn and closure return types `-> Result<T, String>`
may not outnumber its row `CRATE N` in scripts/ratchets/string-errors.tsv
(no row allows none), and a crate's fn signatures with a `workspace_id: &str`
or `session_id: &str` parameter its row in scripts/ratchets/str-ids.tsv (no
row: not measured); lower a row by hand when the count shrinks. A crate's
production lint suppression attributes (`#[allow(...)]`, `#![allow(...)]`,
`#[expect(...)]`, `#![expect(...)]`, plus `allow(...)`/`expect(...)` inside
`#[cfg_attr(PRED, ...)]` or `#![cfg_attr(PRED, ...)]` for any predicate other
than bare `test`, counted once per suppression attribute even when listing
multiple lints) may not outnumber its row `CRATE N` in
scripts/ratchets/suppressions.tsv (no row allows none); run `--tighten
scripts/ratchets/suppressions.tsv` to lower a row after removing suppressions.
The crate rows count production code in `src/` and `crates/*/src/` only. Test
code (`#[cfg(test)]` items and the test modules they load, `cfg_attr(test, ...)`
suppressions, and every `.rs` file under `tests/` and `benches/`, the crates'
included, fixtures excepted) has one
row of its own, `tests N`: test helpers may suppress lints like `dead_code`
that production code must fix, but no more of them than today. The scanner is lexical, not a Rust
parser; it is exact for rustfmt-formatted code.

Comment lines are the exception: scripts/ratchets/comments.tsv caps them per
kind (`rs`, `rs-doc`, `js`, `mjs`, `ts`, `py`, `sh`, and `html` for the
JavaScript in an HTML page's `<script>` elements) over every file
`git ls-files` lists, tests included, except fixtures, fuzz corpora, vendored
code and docs/evidence/ (ADR 0064). `// SAFETY:` comments, shebangs, SPDX
lines, tool directives with a reason and the dashboard page's
`/*langspan:NAME*/` splice markers don't count. `--tighten` on that file
lowers each row to its count.

Catch-all registries are capped in scripts/ratchets/registries.tsv with
tab-separated rows `PATH METRIC N`: `mcp_tool_names` (literal `"langspan_`
substrings in src/mcp.rs), `host_literals` (production `Host {` struct literals
in src/swarm/hosts.rs, excluding declarations and `#[cfg(test)]`),
`vendor_match_arms` (`Self::Variant` and `Vendor::Variant` in `match` arm heads
inside `impl Vendor` in src/install.rs), `check_rule_calls` (rule calls wired
into `def check` in scripts/ratchets.py: `failures +=` and `failures,
improvements = failures + ..., improvements + ...`), `role_and_allow_rows`
(`role` and `allow` rows parsed like namespaces.tsv) and `non_blank_lines`
(non-blank lines in tests/support/mod.rs). Rising above a ceiling or deleting a
watched file fails `--check`; dropping below reports `improved:` and passes,
and `--tighten scripts/ratchets/registries.tsv` lowers ceilings.
"""
import ast
from bisect import bisect_right
import io
import os
import re
import subprocess
import sys
import tokenize
import types

MAX_FILE_LINES = 1500
MAX_FN_LINES = 150
BASELINE_DIR = os.path.join("scripts", "ratchets", "baseline")
LAYERS = ("utility", "infrastructure", "application", "interface")
LAYER_MARK = re.compile(r"^//\s*layer:\s*(\S*)\s*$", re.M)
NAMESPACES = "scripts/ratchets/namespaces.tsv"
ARCHITECTURE = "docs/architecture.md"
STRING_ERRORS = "scripts/ratchets/string-errors.tsv"
STR_IDS = "scripts/ratchets/str-ids.tsv"
SUPPRESSIONS = "scripts/ratchets/suppressions.tsv"
COMMENTS = "scripts/ratchets/comments.tsv"
REGISTRIES = "scripts/ratchets/registries.tsv"
RESTRICTED_COUNTS = "scripts/ratchets/restricted-apis.tsv"
LIB_ALIASES = "scripts/ratchets/lib-aliases.tsv"
SRC_TOP_LEVEL = "scripts/ratchets/src-top-level.tsv"
SCRIPTS_OWNERS = "scripts/ratchets/scripts-owners.tsv"
TEST_BIN_WRITES = "scripts/ratchets/test-bin-writes.tsv"
TEST_EXEC_MODES = "scripts/ratchets/test-exec-modes.tsv"
WALL_CLOCK = "scripts/ratchets/wall-clock.tsv"
WALL_CLOCK_OWNERS = ("src/store.rs",)
_WALL_CLOCK = re.compile(r"\bSystemTime\s*::\s*now\s*\(")
STDOUT_ALLOWLIST = "scripts/ratchets/stdout.tsv"
STDOUT_OWNERS = ("src/cli/",)
_STDOUT_WRITE = re.compile(r"\b(?:print|println)\s*!|\bstdout\s*\(\s*\)")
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
NETWORK_SERVER_OWNERS = ("src/dashboard.rs", "src/daemon/websocket.rs")
_NETWORK_OUTBOUND = re.compile(r"\bTcpStream\s*::\s*connect(?:_timeout)?\s*\(|\bUdpSocket\b|\bToSocketAddrs\b")
_NETWORK_SERVER = re.compile(r"\b(?:TcpListener|TcpStream)\b")
HARD_BANS = {"sql", "git"}
RESTRICTED_APIS = {
    "git": ("start git through crate::git for a caller-owned deadline and bounded output", {
        "src/git.rs": "Runs git with bounded output to the caller's deadline.",
    }),
    "process": ("use the process adapter for the child's lifecycle "
                "(crate::process::bounded for short commands, "
                "crate::process::group for long-running agents, "
                "crate::process::terminal::open_dashboard for setup's dashboard handoff)", {
        "src/process/bounded.rs": "Owns process-group deadlines and bounded output.",
        "src/process/group.rs": "Starts agents in a group the dispatcher can observe and cancel.",
        "src/process/terminal.rs": "Hands the setup terminal to the dashboard.",
    }),
    "sql": ("use crate::store for persisted state or crate::graph for the source index", {
        "src/store.rs": "Owns the SQLite store and its single write path.",
        "src/store/": "Implements the store.",
        "src/graph.rs": "Owns the SQLite source index.",
        "src/graph/compact.rs": "Compacts the source index.",
        "src/graph/head.rs": "Indexes the Git head.",
        "src/graph/query.rs": "Queries the source index.",
        "src/graph/write.rs": "Reads and writes source index rows.",
        "src/hook/hermes/state.rs": "Reads the Hermes host's database.",
    }),
    "sleep": ("wait on an observed event or a caller-owned deadline, "
              "or hold a setup animation frame with pace::hold_frame", {
        "src/process/bounded.rs": "Polls child exit until the caller's deadline.",
        "crates/langspan-windows/src/pipe_client/deadline.rs": "Bounds busy pipe retries by the connection deadline.",
        "src/cli/setup/pace.rs": "Holds a terminal animation frame for a fixed duration.",
    }),
}
ROLES = ("adapter", "feature", "module")
ROLE_MARK = re.compile(r"^//\s*role:\s*(\S*)\s*$", re.M)
MAX_DEPTH = 3
FIX = (
    "split it, or justify the growth in the pull request and run "
    "`python3 -I -B scripts/ratchets.py --record {path}`"
)
TIGHTEN = "run `python3 -I -B scripts/ratchets.py --tighten {path}`"
COUNTS = {
    "pub": ("pub items", "Make the new items pub(crate) or private"),
    "index": ("index expressions", "Use `.get(i)` and handle the missing element"),
    "slice": ("slice expressions", "Use `.get(a..b)` and handle the missing range"),
}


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
_LIB_USE = re.compile(r"^[ \t]*(?:#\[[^\]]*\]\s*)*((?:pub(?:\([^)]*\))?\s+)?use\s+[^;]+;)", re.M)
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




class Baseline:
    def __init__(self, lines=None, pub=0, fns=None, edges=None, index=0, slice=0, fields=None):
        self.lines, self.pub, self.index, self.slice = lines, pub, index, slice
        self.fns = dict(fns or {})
        self.fields = dict(fields or {})
        self.edges = set(edges or ())

    def empty(self):
        counts = any(getattr(self, m) for m in COUNTS)
        return self.lines is None and not counts and not self.fns and not self.edges and not self.fields

    def dump(self):
        rows = []
        if self.lines is not None:
            rows.append(f"lines\t{self.lines}")
        rows += [f"{m}\t{getattr(self, m)}" for m in COUNTS if getattr(self, m)]
        rows += [f"fn\t{n}\t{v}" for n, v in sorted(self.fns.items())]
        rows += [f"fields\t{n}\t{v}" for n, v in sorted(self.fields.items())]
        rows += [f"edge\t{m}" for m in sorted(self.edges)]
        return "".join(r + "\n" for r in rows)


def _baseline_path(root, path):
    return os.path.join(root, BASELINE_DIR, path + ".tsv")


def parse_baseline(text, where):
    b = Baseline()
    for number, line in enumerate(text.split("\n"), 1):
        if not line.strip() or line.startswith("#"):
            continue
        row = line.split("\t")
        try:
            if row[0] in ("lines", *COUNTS) and len(row) == 2:
                setattr(b, row[0], int(row[1]))
            elif row[0] == "fn" and len(row) == 3:
                b.fns[row[1]] = int(row[2])
            elif row[0] == "fields" and len(row) == 3:
                b.fields[row[1]] = int(row[2])
            elif row[0] == "edge" and len(row) == 2:
                b.edges.add(row[1])
            else:
                raise ValueError
        except ValueError:
            raise RatchetError(
                f"{where}:{number}: expected `lines N`, `pub N`, `index N`, `slice N`, "
                f"`fn NAME N`, `fields STRUCT N` or `edge MODULE`, tab-separated; got {line!r}"
            ) from None
    return b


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


def _new_sites(root, files):
    """PATH:LINE of sites added in the work tree, untracked files, or since upstream's merge base."""
    out = _new_comments(root, files)
    untracked = _git(root, "ls-files", "--others", "--exclude-standard", "-z")
    if untracked:
        new_files = {p for p in untracked.split("\0") if p}
        out += [
            f"{p}:{n}"
            for p, lines in sorted(files.items())
            if p in new_files
            for n in lines
            if f"{p}:{n}" not in out
        ]
    return out


TEST_CODE_ROW = "tests"
TEST_CODE_DIRS = ("tests", "benches")


def test_suppression_sites(ws):
    """{path: [line, ...]} of the `allow` and `expect` attributes in test code."""
    out = {path: source.test_suppression_lines() for path, source in ws.sources.items()}
    for path, source in ws.test_sources.items():
        out[path] = sorted(source.suppression_lines() + source.test_suppression_lines())
    crates = os.path.join(ws.root, "crates")
    bases = [""] + sorted("crates/" + d for d in (os.listdir(crates) if os.path.isdir(crates) else ()))
    for base in bases:
        for top in TEST_CODE_DIRS:
            for here, subdirs, files in os.walk(os.path.join(ws.root, base, top)):
                subdirs[:] = sorted(d for d in subdirs if d not in UNCOUNTED_DIRS)
                for f in sorted(files):
                    if f.endswith(".rs"):
                        path = os.path.relpath(os.path.join(here, f), ws.root).replace(os.sep, "/")
                        with open(os.path.join(ws.root, path), encoding="utf-8") as fh:
                            source = Source(fh.read())
                        out[path] = sorted(source.suppression_lines() + source.test_suppression_lines())
    return {p: lines for p, lines in sorted(out.items()) if lines}


def _suppression_ceiling(ws):
    """(failures, improvements) of each crate's lint suppressions, and test code's, against SUPPRESSIONS."""
    allowed = load_crate_rows(ws.root, SUPPRESSIONS)
    by_crate = {}
    for path, source in sorted(ws.sources.items()):
        by_crate.setdefault(ws.crate_of[path], {})[path] = source.suppression_lines()
    failures, improvements = [], []
    for crate, files in sorted(by_crate.items()):
        actual, cap = sum(map(len, files.values())), allowed.get(crate, 0)
        if actual > cap:
            non_empty = {p: ls for p, ls in files.items() if ls}
            new = _new_sites(ws.root, non_empty)
            if new:
                where = f"new: {', '.join(new[:10])}"
            elif actual <= 10:
                where = "in: " + ", ".join(
                    f"{p}:{n}" for p, ls in sorted(non_empty.items()) for n in ls
                )
            else:
                top = sorted(non_empty.items(), key=lambda f: (-len(f[1]), f[0]))[:5]
                where = "in: " + ", ".join(f"{p} ({len(ls)})" for p, ls in top)
            failures.append(
                f"crate {crate}: {actual} lint suppressions, cap {cap}, {actual - cap} more; "
                f"{where}. Fix the warning instead of adding #[allow]/#[expect]"
            )
        elif actual < cap:
            improvements.append(
                f"crate {crate}: {actual} lint suppressions, cap {cap}; "
                f"run `python3 -I -B scripts/ratchets.py --tighten {SUPPRESSIONS}`"
            )
    tests = test_suppression_sites(ws)
    actual, cap = sum(map(len, tests.values())), allowed.get(TEST_CODE_ROW, 0)
    if actual > cap:
        new = _new_sites(ws.root, tests)
        top = sorted(tests.items(), key=lambda f: (-len(f[1]), f[0]))[:5]
        where = f"new: {', '.join(new[:10])}" if new else "in: " + ", ".join(f"{p} ({len(ls)})" for p, ls in top)
        failures.append(
            f"test code: {actual} lint suppressions, cap {cap}, {actual - cap} more; {where}. "
            "Use the helper, remove it, or move it where every test that loads it uses it, "
            "instead of adding #[allow]/#[expect]"
        )
    elif actual < cap:
        improvements.append(
            f"test code: {actual} lint suppressions, cap {cap}; "
            f"run `python3 -I -B scripts/ratchets.py --tighten {SUPPRESSIONS}`"
        )
    return failures, improvements


def tighten_suppressions(root):
    """Lower each row of SUPPRESSIONS to its crate's current count, never raising one."""
    ws, full = Workspace(root), os.path.join(root, SUPPRESSIONS)
    caps = load_crate_rows(root, SUPPRESSIONS)
    counts = {TEST_CODE_ROW: sum(map(len, test_suppression_sites(ws).values()))}
    for path, source in ws.sources.items():
        crate = ws.crate_of[path]
        counts[crate] = counts.get(crate, 0) + source.suppressions()
    with open(full, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        crate = row.split("\t")[0]
        if row.strip() and not row.startswith("#"):
            rows[at] = f"{crate}\t{min(caps[crate], counts.get(crate, 0))}"
    with open(full, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


_GIT_ARGUMENT = re.compile(r"\s*" + _GIT_MARK + r"\s*[,)]")
_COMMAND_ALIAS = re.compile(r"\bCommand\s+as\s+(\w+)")
_SQL = re.compile(r"\brusqlite\b|\.\s*(execute|execute_batch|prepare|prepare_cached|query_row)\s*\(")
_SLEEP_PATH = r"\b(?:thread|tokio\s*::\s*time)\s*::\s*sleep"
_SLEEP_IMPORT = re.compile(r"\buse\s+(?:std\s*::\s*)?" + _SLEEP_PATH + r"(?:\s+as\s+(\w+))?\s*;")
_CALL_DELIMITERS = re.compile(r"[][(){},]")


def _sqlite_execute(text, start):
    depth = commas = 0
    for match in _CALL_DELIMITERS.finditer(text, start):
        token = match.group()
        if token == ")" and depth == 0:
            break
        if token == "," and depth == 0:
            commas += 1
            if commas == 3:
                return False
        elif token in "([{":
            depth += 1
        elif token in ")]}":
            depth -= 1
    return True


def restricted_lines(source):
    text = source.api_text
    hits = {api: [] for api in RESTRICTED_APIS}
    commands = ["Command", *_COMMAND_ALIAS.findall(source.text)]
    constructor = re.compile(r"\b(?:" + "|".join(commands) + r")\s*::\s*new\s*\(")
    sleep_names = [_SLEEP_PATH, *(r"\b" + (alias or "sleep") for alias in _SLEEP_IMPORT.findall(source.text))]
    sleep = re.compile("(?:" + "|".join(sleep_names) + r")\s*\(")
    for api, pattern in (("process", constructor), ("sql", _SQL), ("sleep", sleep)):
        for match in pattern.finditer(text):
            line = bisect_right(source._starts, match.start())
            if line - 1 in source.excluded:
                continue
            if api == "sql" and match.group(1) == "execute" and not _sqlite_execute(text, match.end()):
                continue
            kind = "git" if api == "process" and _GIT_ARGUMENT.match(text, match.end()) else api
            hits[kind].append(line)
    return hits


def load_restricted_counts(root):
    rows = {}
    table = os.path.join(root, RESTRICTED_COUNTS)
    if os.path.isfile(table):
        with open(table, encoding="utf-8") as f:
            for number, line in enumerate(f, 1):
                fields = line.rstrip("\n").split("\t")
                at = f"{RESTRICTED_COUNTS}:{number}"
                if len(fields) != 3 or fields[0] not in RESTRICTED_APIS or not fields[2].isdigit():
                    raise RatchetError(f"{at}: expected API, file and positive count, tab-separated")
                api, path, count = fields
                if api in HARD_BANS:
                    raise RatchetError(f"{at}: {api} does not allow a baseline. {RESTRICTED_APIS[api][0].capitalize()} (ORG-003)")
                if int(count) <= 0 or (api, path) in rows:
                    raise RatchetError(f"{at}: expected one positive count for {api} in {path}")
                rows[api, path] = (int(count), at)
    return rows


def restricted_failures(ws):
    rows = load_restricted_counts(ws.root)
    uses = {}
    for path, source in ws.sources.items():
        for api, lines in restricted_lines(source).items():
            exceptions = RESTRICTED_APIS[api][1]
            if lines and path not in exceptions and not any(
                path.startswith(p) for p in exceptions if p.endswith("/")
            ):
                uses[api, path] = lines
    failures = []
    for api, path in sorted(uses.keys() | rows.keys()):
        lines = uses.get((api, path), [])
        allowed, at = rows.get((api, path), (0, None))
        if len(lines) > allowed:
            sites = ", ".join(f"{path}:{line}" for line in lines)
            fix = RESTRICTED_APIS[api][0]
            rule = (f"direct {api} outside its owner" if api in HARD_BANS
                    else f"{api} count {len(lines)} exceeds baseline {allowed}")
            failures.append(f"{sites}: {rule}. {fix.capitalize()} (ORG-003)")
        elif len(lines) < allowed:
            action = f"lower the count to {len(lines)}" if lines else "remove the row (0 uses)"
            failures.append(f"{at}: {path} has fewer direct {api} uses. {action}")
    return failures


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


def wall_clock_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _WALL_CLOCK,
        WALL_CLOCK_OWNERS,
        WALL_CLOCK,
        "SystemTime::now",
        "Use Instant or crate::time::clock::now_ms for deadlines, and crate::store::wall_now_ms for ages shown to people",
    )


def stdout_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _STDOUT_WRITE,
        STDOUT_OWNERS,
        STDOUT_ALLOWLIST,
        "stdout output",
        "Write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a "
        "plain line, and keep stdout for CLI and protocol output under src/cli/",
    )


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


def network_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _NETWORK_OUTBOUND,
        (),
        None,
        "outbound network socket API",
        "Remove outbound network or datagram socket calls; LangSpan makes no telemetry or undocumented network calls",
    ) + _pattern_ratchet_failures(
        ws,
        _NETWORK_SERVER,
        NETWORK_SERVER_OWNERS,
        None,
        "network socket API",
        "Keep TCP listeners inside the documented loopback servers (src/dashboard.rs, src/daemon/websocket.rs)",
    )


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


def load_scripts_owners(root):
    """(ceiling, {path: (owner, consumer_file_or_None)}) from SCRIPTS_OWNERS, or None when absent."""
    table = os.path.join(root, SCRIPTS_OWNERS)
    if not os.path.isfile(table):
        return None
    ceiling, rows = None, {}
    with open(table, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            at = f"{SCRIPTS_OWNERS}:{number}"
            if fields[0] == "ceiling":
                if len(fields) != 2 or not fields[1].isdigit():
                    raise RatchetError(
                        f"{at}: expected `ceiling\\tN`, tab-separated; got {line.rstrip()!r}"
                    )
                if ceiling is not None:
                    raise RatchetError(f"{at}: duplicate ceiling row")
                ceiling = int(fields[1])
                continue
            if len(fields) == 3 and fields[2].strip() == "manual":
                raise RatchetError(
                    f"{at}: {fields[0]} is run by hand; name the doc that tells a person to run it: "
                    f"`scripts/NAME\\tOWNER\\tmanual\\tDOC`"
                )
            if len(fields) == 3:
                path, owner, consumer = fields
                doc = None
            elif len(fields) == 4 and fields[2] == "manual":
                path, owner, consumer, doc = fields
            else:
                raise RatchetError(
                    f"{at}: expected `scripts/NAME\\tOWNER\\tCONSUMER` or "
                    f"`scripts/NAME\\tOWNER\\tmanual\\tDOC`, tab-separated; got {line.rstrip()!r}"
                )
            parts = path.split("/")
            if len(parts) != 2 or parts[0] != "scripts" or not parts[1] or parts[1].startswith("."):
                raise RatchetError(
                    f"{at}: expected a direct child of scripts/ (scripts/NAME); got {path!r}"
                )
            owner, consumer = owner.strip(), consumer.strip()
            doc = doc.strip() if doc is not None else None
            if not owner or not consumer or (doc is not None and not doc):
                raise RatchetError(f"{at}: owner and consumer must be non-empty; got {line.rstrip()!r}")
            consumer_file = doc if consumer == "manual" else consumer
            if consumer_file is not None and (
                os.path.isabs(consumer_file) or ".." in consumer_file.split("/")
            ):
                raise RatchetError(
                    f"{at}: consumer must be a repository-relative path; got {consumer_file!r}"
                )
            if path in rows:
                raise RatchetError(f"{at}: duplicate scripts/ owner row {path!r}")
            rows[path] = (owner, consumer_file)
    if ceiling is None:
        raise RatchetError(f"{SCRIPTS_OWNERS}: missing required `ceiling\\tN` row")
    return ceiling, rows


def scripts_owners_failures(root):
    """Enforce scripts/ ownership rows, consumer references and shrink-only entry ceiling."""
    loaded = load_scripts_owners(root)
    if loaded is None:
        return []
    ceiling, rows = loaded
    scripts_dir = os.path.join(root, "scripts")
    entries = {}
    if os.path.isdir(scripts_dir):
        for entry in sorted(os.listdir(scripts_dir)):
            if not entry.startswith(".") and entry != "__pycache__":
                entries[f"scripts/{entry}"] = entry
    failures = []
    count = len(entries)
    if count > ceiling:
        failures.append(
            f"scripts/ has {count} entries, {ceiling} allowed; fold new tooling into an "
            "existing script or retire one before adding to scripts/"
        )
    elif count < ceiling:
        failures.append(
            f"{SCRIPTS_OWNERS}: scripts/ has {count} entries, fewer than the {ceiling} "
            f"allowed; lower ceiling to {count}"
        )
    for path in sorted(set(entries) - set(rows)):
        failures.append(
            f"{path}: no owner row; add it to {SCRIPTS_OWNERS} with its owner and the file that runs it"
        )
    for path in sorted(set(rows) - set(entries)):
        failures.append(
            f"{SCRIPTS_OWNERS}: {path} does not exist; remove its row and lower the ceiling"
        )
    consumer_cache = {}
    for path in sorted(set(entries) & set(rows)):
        _, consumer = rows[path]
        if consumer is None:
            continue
        if consumer == path or consumer.startswith(path + "/"):
            failures.append(
                f"{path}: consumer {consumer} cannot be inside {path}; "
                f"point {SCRIPTS_OWNERS} to an external caller"
            )
            continue
        full = os.path.join(root, consumer)
        if not os.path.isfile(full):
            failures.append(
                f"{path}: consumer {consumer} does not exist; "
                f"point {SCRIPTS_OWNERS} to the file that runs it or delete the unused script"
            )
            continue
        if consumer not in consumer_cache:
            with open(full, encoding="utf-8", errors="replace") as fh:
                consumer_cache[consumer] = fh.read()
        name = entries[path]
        if name not in consumer_cache[consumer]:
            failures.append(
                f"{path}: consumer {consumer} does not mention {name}; "
                f"point {SCRIPTS_OWNERS} to the file that runs it or delete the unused script"
            )
    return failures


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


def load_baselines(root):
    base, out = os.path.join(root, BASELINE_DIR), {}
    for here, _, files in os.walk(base):
        for f in files:
            if f.endswith(".tsv"):
                full = os.path.join(here, f)
                path = os.path.relpath(full, base)[: -len(".tsv")].replace(os.sep, "/")
                with open(full, encoding="utf-8") as fh:
                    out[path] = parse_baseline(fh.read(), os.path.relpath(full, root).replace(os.sep, "/"))
    return out


def save_baseline(root, path, baseline):
    target = _baseline_path(root, path)
    if baseline.empty():
        if os.path.exists(target):
            os.remove(target)
        return
    os.makedirs(os.path.dirname(target), exist_ok=True)
    with open(target, "w", encoding="utf-8") as f:
        f.write(baseline.dump())


COMMENT_KINDS = {".rs": "rs", ".js": "js", ".cjs": "js", ".mjs": "mjs", ".ts": "ts", ".tsx": "ts",
                 ".py": "py", ".sh": "sh", ".html": "html"}
COMMENT_KEYS = ("rs", "rs-doc", "js", "mjs", "ts", "py", "sh", "html")
UNCOUNTED_DIRS = {"fixtures", "corpus", "vendor", "node_modules"}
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


def _git(root, *args):
    done = subprocess.run(["git", "-C", root, "-c", "core.quotePath=false", *args],
                          capture_output=True, text=True)
    return done.stdout if done.returncode == 0 else None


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


def _totals(ws, baselines, metric):
    """{crate: (actual, allowed)}: a crate's allowance is the sum of its files'."""
    totals = {}
    for path, source in ws.sources.items():
        actual, allowed = totals.get(ws.crate_of[path], (0, 0))
        b = baselines.get(path)
        totals[ws.crate_of[path]] = (actual + source.count(metric), allowed + (getattr(b, metric) if b else 0))
    return totals


def check(root):
    """(failures, improvements), each a list of messages."""
    ws, baselines = Workspace(root), load_baselines(root)
    failures, improvements = [], []
    for path, source in ws.sources.items():
        b = baselines.get(path) or Baseline()
        fix, tighten = FIX.format(path=path), TIGHTEN.format(path=path)
        lines = source.production_lines()
        limit = b.lines if b.lines is not None else MAX_FILE_LINES
        if lines > limit:
            what = f"baseline {b.lines}" if b.lines is not None else f"the {MAX_FILE_LINES}-line limit"
            failures.append(f"{path}: {lines} production lines, over {what} by {lines - limit}; {fix}")
        elif b.lines is not None and lines < b.lines:
            improvements.append(f"{path}: {lines} production lines, baseline {b.lines}; {tighten}")
        fns = source.functions()
        for name, length in sorted(fns.items()):
            limit = max(b.fns.get(name, 0), MAX_FN_LINES)
            if length > limit:
                what = f"baseline {b.fns[name]}" if name in b.fns else f"the {MAX_FN_LINES}-line limit"
                failures.append(f"{path}: fn {name} is {length} lines, over {what} by {length - limit}; {fix}")
        for name, base in sorted(b.fns.items()):
            if fns.get(name, 0) < base:
                improvements.append(f"{path}: fn {name} is {fns.get(name, 0)} lines, baseline {base}; {tighten}")
        for name, base in sorted(b.fields.items()):
            count = source.pub_fields(name)
            if count is None:
                failures.append(f"{path}: no struct {name}, which its `fields` row counts; move the row "
                                "to the baseline of the file that defines it")
            elif count > base:
                failures.append(f"{path}: struct {name} has {count} pub fields, baseline {base}; make the "
                                "new fields pub(crate), with a read accessor where callers outside need one")
            elif count < base:
                improvements.append(f"{path}: struct {name} has {count} pub fields, baseline {base}; {tighten}")
    for metric, (what, how) in COUNTS.items():
        base = {p: getattr(baselines[p], metric) if p in baselines else 0 for p in ws.sources}
        for crate, (actual, allowed) in sorted(_totals(ws, baselines, metric).items()):
            grown = [
                f"{p} {s.count(metric)} (baseline {base[p]})"
                for p, s in sorted(ws.sources.items())
                if ws.crate_of[p] == crate and s.count(metric) > base[p]
            ]
            if actual > allowed:
                failures.append(
                    f"crate {crate}: {actual} {what}, baseline {allowed}, {actual - allowed} more; "
                    f"grown: {', '.join(grown)}. {how}, or justify "
                    "them in the pull request and run `python3 -I -B scripts/ratchets.py --record FILE` "
                    "for each grown file"
                )
            elif actual < allowed:
                improvements.append(
                    f"crate {crate}: {actual} {what}, baseline {allowed}; run "
                    f"`python3 -I -B scripts/ratchets.py --tighten FILE` for each file that lost {what}"
                )
    debt = ws.debt()
    for module in sorted(ws.edges()):
        path = ws.module_root(module)
        if not path:
            continue
        rows = set().union(*(baselines[p].edges for p in ws.sources if ws.module_of(p) == module and p in baselines))
        allowed = {r: ws.resolve(r.split("::"), use=False) for r in rows}
        for target, reason in sorted(debt.get(module, {}).items()):
            if target not in allowed.values():
                failures.append(
                    f"{path}: module {module} now depends on {target}, a new {reason} edge. "
                    f"Move the shared item to a lower module, or justify the edge in the pull "
                    f"request and run `python3 -I -B scripts/ratchets.py --record {path}`"
                )
        for row in sorted(r for r, node in allowed.items() if node not in debt.get(module, {})):
            improvements.append(f"{path}: edge {module} -> {row} is no longer debt; "
                                + TIGHTEN.format(path=path))
    failures += ws.layout()
    failures += lib_alias_failures(ws)
    failures += scripts_owners_failures(root)
    failures += restricted_failures(ws)
    failures += test_executable_write_failures(root)
    failures += test_raw_exec_mode_failures(root)
    failures += wall_clock_failures(ws)
    failures += stdout_failures(ws)
    failures += stderr_json_failures(ws)
    failures += network_failures(ws)
    for name, *rule in CEILINGS:
        grown, shrunk = _ceiling(ws, load_crate_rows(root, name), name, *rule)
        failures, improvements = failures + grown, improvements + shrunk
    grown, shrunk = _suppression_ceiling(ws)
    failures, improvements = failures + grown, improvements + shrunk
    grown, shrunk = _comment_ceiling(root)
    failures, improvements = failures + grown, improvements + shrunk
    grown, shrunk = _registry_ceiling(root)
    failures, improvements = failures + grown, improvements + shrunk
    for path in sorted(set(baselines) - set(ws.sources)):
        improvements.append(f"{path}: no longer measured; {TIGHTEN.format(path=path)} to delete its baseline")
    return failures, improvements


def tighten(root, path):
    """Lower PATH's baseline to its current numbers, never raising one."""
    if path == COMMENTS:
        tighten_comments(root)
        return
    if path == SUPPRESSIONS:
        tighten_suppressions(root)
        return
    if path == REGISTRIES:
        tighten_registries(root)
        return
    ws, baselines = Workspace(root), load_baselines(root)
    b = baselines.get(path)
    if path not in ws.sources:
        save_baseline(root, path, Baseline())
        return
    if b is None:
        return
    source = ws.sources[path]
    lines = source.production_lines()
    if b.lines is not None and lines < b.lines:
        b.lines = lines if lines > MAX_FILE_LINES else None
    fns = source.functions()
    for name, base in list(b.fns.items()):
        b.fns[name] = min(base, fns.get(name, 0))
        if b.fns[name] <= MAX_FN_LINES:
            del b.fns[name]
    for name, base in b.fields.items():
        count = source.pub_fields(name)
        b.fields[name] = base if count is None else min(base, count)
    for metric in COUNTS:
        actual, allowed = _totals(ws, baselines, metric)[ws.crate_of[path]]
        mine = getattr(b, metric)
        setattr(b, metric, mine - max(0, min(mine - source.count(metric), allowed - actual)))
    module = ws.module_of(path)
    debt = ws.debt().get(module, {}) if module else {}
    b.edges = {r for r in b.edges if ws.resolve(r.split("::"), use=False) in debt}
    save_baseline(root, path, b)


def record(root, path):
    """Set PATH's baseline to its current numbers, raising any that grew."""
    ws = Workspace(root)
    if path not in ws.sources:
        raise RatchetError(f"{path}: not a measured source file; give a path under src/ or crates/*/src/")
    source = ws.sources[path]
    lines = source.production_lines()
    module = ws.module_of(path)
    kept = (load_baselines(root).get(path) or Baseline()).fields
    counts = {n: source.pub_fields(n) for n in kept}
    save_baseline(root, path, Baseline(
        lines=lines if lines > MAX_FILE_LINES else None,
        pub=source.pub_items(),
        index=source.count("index"),
        slice=source.count("slice"),
        fns={n: v for n, v in source.functions().items() if v > MAX_FN_LINES},
        fields={n: kept[n] if counts[n] is None else counts[n] for n in kept},
        edges=set(ws.debt().get(module, {})) if module and ws.module_root(module) == path else (),
    ))


USAGE = __doc__.split("\n\n")[1]


def main(argv):
    if len(argv) < 2 or argv[1] not in ("--check", "--tighten", "--record"):
        print(f"usage:\n{USAGE}", file=sys.stderr)
        return 2
    args, root = argv[2:], "."
    if "--root" in args:
        at = args.index("--root")
        if at + 1 >= len(args):
            print("--root needs a directory", file=sys.stderr)
            return 2
        root = args[at + 1]
        del args[at : at + 2]
    try:
        if argv[1] == "--check":
            if len(args) > 1:
                print(f"usage:\n{USAGE}", file=sys.stderr)
                return 2
            failures, improvements = check(args[0] if args else root)
            for line in improvements:
                print(f"improved: {line}")
            for line in failures:
                print(f"FAILED: {line}")
            print(f"ratchets: {len(failures)} failed, {len(improvements)} can be tightened")
            return 1 if failures else 0
        if not args:
            print(f"{argv[1]} needs at least one FILE", file=sys.stderr)
            return 2
        for path in args:
            (tighten if argv[1] == "--tighten" else record)(root, path.replace(os.sep, "/"))
        return 0
    except (RatchetError, OSError, UnicodeDecodeError) as e:
        print(f"ratchets: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
