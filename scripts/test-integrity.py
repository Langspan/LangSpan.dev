#!/usr/bin/env python3
"""Check that a green test result is real.

  test-integrity.py counts FILE [--summaries N]
      Read the saved output of cargo nextest or cargo test. Green means a
      summary is present, at least one test ran, every test that ran passed
      (none failed or timed out), and no line reports an error such as a
      failed build. With --summaries N, the output must hold N summaries,
      one per shard or per test binary, so a missing shard is caught.
      Anything else is inconclusive or failed, never green.

  test-integrity.py diff [--base REV] [--json PATH]
      List what the change from the merge base with REV (default
      origin/main) to the working tree does to the checks: removed test
      functions, removed assertions, new ignore markers, deleted or renamed
      test files, changed golden files, and changed CI workflows or test
      selection. With --json PATH, write the structured findings to PATH as
      JSON without changing stdout or exit codes. Exit 1 when anything is
      listed, so each item gets a stated reason in the pull request. It
      reports; it judges nothing.

      Rust is read by two engines; the last line of stdout names those that
      ran. The text engine matches changed diff lines. The parse engine
      (tree-sitter) compares functions by file, module and name, then by
      name across files; ignores strings, comments, nested functions, code
      after `return;`, `if false` and cfgs that cannot hold; and counts a
      file only when a crate root reaches it through `mod` declarations. At
      the merge base an undeclared cfg name may hold; in the working tree it
      does not. --engine auto (default) lists the union of both, so the
      parse engine only adds findings; without its venv the text engine runs
      alone, stdout says why and --json adds `engine_warning`.
      --require-parse (or LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE=1) makes
      that an error (exit 2). --engine text or parse runs one engine; both
      is auto plus, with --json, `engine`, `parse_verdict` and
      `text_verdict` (each engine's findings, null when it did not run) and
      `disagreements` ({"type": "text_only" or "parse_only", "finding"}).
      --deadline SECONDS stops the parse engine in time to finish within
      SECONDS and keeps the text result.

  test-integrity.py setup
      Create the parse engine's venv under the repository's Git common
      directory (langspan/test-integrity-venv, or $LANGSPAN_TEST_INTEGRITY_VENV)
      from the hash-pinned wheels in scripts/ratchets/test-integrity-requirements.txt.
      The diff command re-executes itself with that venv's interpreter.

  test-integrity.py fence FILE
      Print FILE wrapped in a Markdown text fence longer than any backtick
      run in FILE.

  test-integrity.py approval --head-sha SHA --author LOGIN --reviews-json FILE
      Exit 0 when FILE contains an active APPROVED review on SHA from a
      GitHub User other than LOGIN with OWNER, MEMBER or COLLABORATOR
      association; exit 1 otherwise.

  test-integrity.py merge-group-pr REF [--base REV] [--head REV]
      Print the pull request number from a GitHub merge-queue head ref
      (gh-readonly-queue/<base>/pr-<N>-<sha>) and exit 0. With --base REV,
      also verify that REV..HEAD (or REV..--head) contains one first-parent
      commit (one pull request in the merge group); exit 1 otherwise.
"""

import contextlib
import hashlib
import json
import os
import re
import signal
import subprocess
import sys
import time

NEXTEST = re.compile(r"Summary \[[^\]]*\]\s+(\d+) tests? run: (.*)")
CARGO = re.compile(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored")
ERROR = re.compile(r"^error(\[|:)", re.M)
TEST_PATH = re.compile(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$")
GOLDEN = re.compile(r"(^|/)tests/golden/")
SELECTION = re.compile(
    r"^(\.github/workflows/|\.config/nextest\.toml$|scripts/check\.sh$"
    r"|scripts/ci-test-times\.tsv$|scripts/ci-changes\.sh$|(.+/)?\.gitattributes$)"
)
ASSERT = re.compile(r"\b(assert(_eq|_ne|_matches)?!|prop_assert(_eq|_ne)?!|should_panic)")
TEST_ATTR = re.compile(r"#\[(test|tokio::test|rstest)\b|proptest!")
IGNORE = re.compile(r"#\[ignore|cfg_attr\([^)]*ignore")
HEX_SHA = re.compile(r"^[0-9a-f]{40}$")
MERGE_GROUP_PR = re.compile(r"^(?:refs/heads/)?gh-readonly-queue/.+/pr-([0-9]+)-[0-9a-f]+$")
APPROVER_ASSOCIATIONS = frozenset({"OWNER", "MEMBER", "COLLABORATOR"})
C_ESCAPES = {
    "a": 0x07,
    "b": 0x08,
    "f": 0x0C,
    "n": 0x0A,
    "r": 0x0D,
    "t": 0x09,
    "v": 0x0B,
    "\\": 0x5C,
    '"': 0x22,
}


def counts(path, summaries=None):
    text = open(path, encoding="utf-8", errors="replace").read()
    run = passed = 0
    found = 0
    invalid_summary = False
    for m in NEXTEST.finditer(text):
        found += 1
        invalid_summary |= int(m.group(1)) == 0
        run += int(m.group(1))
        tally = re.match(r"(\d+) passed(?: \([^)]+\))?(?:,|$)", m.group(2))
        if tally:
            passed += int(tally.group(1))
        else:
            invalid_summary = True
    for m in CARGO.finditer(text):
        found += 1
        observed = int(m.group(2)) + int(m.group(3))
        invalid_summary |= m.group(1) != "ok" or observed == 0
        run += observed
        passed += int(m.group(2))
    if not found:
        print("test-integrity: inconclusive: no test summary in the output")
        return 1
    print(f"test-integrity: {found} summaries, {run} run, {passed} passed, {run - passed} not passed")
    if summaries is not None and found != summaries:
        print(f"test-integrity: inconclusive: expected {summaries} summaries, found {found}")
        return 1
    if invalid_summary:
        print("test-integrity: a summary failed or ran zero tests")
        return 1
    if ERROR.search(text):
        print("test-integrity: failed: the output reports an error")
        return 1
    return 0 if passed == run else 1


def git(*args):
    return subprocess.run(
        ["git", "--no-optional-locks", "-c", "core.attributesFile=/dev/null", *args],
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def unquote_git_path(token):
    if len(token) < 2 or not (token.startswith('"') and token.endswith('"')):
        return token
    body = token[1:-1]
    buf = bytearray()
    index = 0
    while index < len(body):
        ch = body[index]
        if ch != "\\":
            buf.extend(ch.encode("utf-8"))
            index += 1
            continue
        index += 1
        if index >= len(body):
            buf.append(ord("\\"))
            break
        esc = body[index]
        if esc in C_ESCAPES:
            buf.append(C_ESCAPES[esc])
            index += 1
        elif (
            index + 2 < len(body)
            and all("0" <= c <= "7" for c in body[index : index + 3])
            and int(body[index : index + 3], 8) <= 0xFF
        ):
            buf.append(int(body[index : index + 3], 8))
            index += 3
        else:
            buf.extend(esc.encode("utf-8"))
            index += 1
    return buf.decode("utf-8", errors="replace")


def _read_quoted_token(text, start):
    index = start + 1
    while index < len(text):
        ch = text[index]
        if ch == "\\":
            index += 2
            continue
        if ch == '"':
            return text[start : index + 1], index + 1
        index += 1
    return None, start


def _strip_diff_prefix(path, prefix):
    return path[len(prefix) :] if path.startswith(prefix) else path


def parse_diff_git_path(line):
    prefix = "diff --git "
    if not line.startswith(prefix):
        return None
    rest = line[len(prefix) :]
    if not rest:
        return None
    if rest.startswith('"'):
        src_tok, end = _read_quoted_token(rest, 0)
        if src_tok is None or end >= len(rest) or rest[end] != " ":
            return None
        dst_tok = rest[end + 1 :]
        src = _strip_diff_prefix(unquote_git_path(src_tok), "a/")
        dst = _strip_diff_prefix(unquote_git_path(dst_tok), "b/")
        return dst or src or None
    if rest.endswith('"'):
        marker = ' "b/'
        pos = rest.find(marker)
        if pos != -1:
            src = _strip_diff_prefix(rest[:pos], "a/")
            dst = _strip_diff_prefix(unquote_git_path(rest[pos + 1 :]), "b/")
            return dst or src or None
    if len(rest) >= 5 and len(rest) % 2 == 1:
        mid = len(rest) // 2
        if (
            rest[mid] == " "
            and rest.startswith("a/")
            and rest[mid + 1 :] == "b/" + rest[2:mid]
        ):
            return rest[2:mid]
    if rest.startswith("a/") and " b/" in rest:
        _, dst_part = rest.rsplit(" b/", 1)
        if dst_part:
            return dst_part
    return None


def parse_header_path(rest, prefix):
    if rest == "/dev/null":
        return None
    if rest.endswith("\t"):
        rest = rest[:-1]
    unquoted = unquote_git_path(rest)
    if unquoted.startswith(prefix):
        return unquoted[len(prefix) :]
    return unquoted or None


def iter_name_status(raw):
    tokens = raw.split("\0")
    index = 0
    while index < len(tokens) and tokens[index]:
        status = tokens[index]
        index += 1
        if status.startswith(("R", "C")):
            if index + 1 >= len(tokens):
                break
            yield status, [tokens[index], tokens[index + 1]]
            index += 2
        else:
            if index >= len(tokens):
                break
            yield status, [tokens[index]]
            index += 1


def parse_rust_diff(diff_text):
    current = None
    in_hunk = False
    for line in diff_text.splitlines():
        if line.startswith("diff --git "):
            in_hunk = False
            current = parse_diff_git_path(line)
            continue
        if not in_hunk:
            if line.startswith("--- "):
                parsed = parse_header_path(line[4:], "a/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("+++ "):
                parsed = parse_header_path(line[4:], "b/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("@@ "):
                in_hunk = True
            continue
        path = current or "<unknown>"
        if line.startswith("-") and TEST_ATTR.search(line):
            yield "removed_test", path, line[1:].strip()[:80]
        elif line.startswith("-") and ASSERT.search(line):
            yield "removed_assertion", path, line[1:].strip()[:80]
        elif line.startswith("+") and IGNORE.search(line):
            yield "new_ignore_marker", path, line[1:].strip()[:80]


def finding(kind, path, detail):
    if kind == "removed_test":
        return f"removed test in {path}: {detail}", kind, path, detail
    if kind == "removed_assertion":
        return f"removed assertion in {path}: {detail}", kind, path, detail
    if kind == "new_ignore_marker":
        return f"new ignore marker in {path}", kind, path, detail
    return detail, kind, path, detail


def file_findings(since):
    out = []
    name_status_raw = git(
        "diff", "--name-status", "-z", "-M", "--no-color", "--no-ext-diff", "--no-textconv", since
    )
    for status, paths in iter_name_status(name_status_raw):
        path = paths[-1]
        if status.startswith("D") and TEST_PATH.search(paths[0]):
            out.append(finding("deleted_test_file", paths[0], f"deleted test file: {paths[0]}"))
        elif status.startswith("R") and TEST_PATH.search(paths[0]):
            detail = f"{paths[0]} -> {path}"
            out.append((f"renamed test file: {detail}", "renamed_test_file", paths[0], detail))
        if GOLDEN.search(path) and not status.startswith("A"):
            out.append(finding("changed_golden_file", path, f"changed golden file: {path}"))
        if SELECTION.search(path):
            out.append(finding("changed_ci_or_selection", path, f"changed CI or test selection: {path}"))
        elif SELECTION.search(paths[0]):
            out.append(finding("changed_ci_or_selection", paths[0], f"changed CI or test selection: {paths[0]}"))
    return out


def text_rust_findings(since):
    rust_diff = git(
        "diff",
        "-U0",
        "--no-color",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--text",
        "--no-ext-diff",
        "--no-textconv",
        since,
        "--",
        "*.rs",
    )
    return [finding(kind, path, snippet) for kind, path, snippet in parse_rust_diff(rust_diff)]


class EngineUnavailable(Exception):
    pass


class ParseTimeout(Exception):
    pass


PINS = {"tree-sitter": "0.27.0", "tree-sitter-rust": "0.24.2"}


def venv_dir():
    override = os.environ.get("LANGSPAN_TEST_INTEGRITY_VENV")
    if override:
        return os.path.abspath(override)
    common = git("rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    return os.path.join(common, "langspan", "test-integrity-venv")


def venv_python(venv):
    return os.path.join(venv, "Scripts", "python.exe") if os.name == "nt" else os.path.join(venv, "bin", "python")


def parser_problem():
    """None when the pinned parser wheels are importable here, else why not."""
    import importlib.metadata
    for dist, pin in PINS.items():
        try:
            found = importlib.metadata.version(dist)
        except importlib.metadata.PackageNotFoundError:
            return f"{dist} is not installed"
        if found != pin:
            return f"{dist} {found} is installed, but {pin} is pinned"
    return None


def reexec_into_venv(argv):
    if os.environ.get("LANGSPAN_TEST_INTEGRITY_REEXEC") or parser_problem() is None:
        return
    try:
        python = venv_python(venv_dir())
    except (OSError, subprocess.CalledProcessError):
        return
    if os.access(python, os.X_OK):
        env = {**os.environ, "LANGSPAN_TEST_INTEGRITY_REEXEC": "1"}
        try:
            os.execve(python, [python, "-I", "-B", os.path.abspath(__file__), *argv], env)
        except OSError:
            return


def setup():
    venv = venv_dir()
    requirements = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ratchets", "test-integrity-requirements.txt")
    if not os.path.isfile(requirements):
        print(f"test-integrity: missing {requirements}", file=sys.stderr)
        return 2
    os.makedirs(os.path.dirname(venv), exist_ok=True)
    subprocess.run([sys.executable, "-I", "-m", "venv", "--clear", venv], check=True)
    python = venv_python(venv)
    subprocess.run(
        [python, "-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-input",
         "--only-binary=:all:", "--require-hashes", "-r", requirements],
        check=True,
    )
    subprocess.run([python, "-I", "-c", "import tree_sitter, tree_sitter_rust"], check=True)
    print(f"test-integrity: parse engine ready in {venv}")
    return 0


ASSERT_MACROS = frozenset(
    {"assert", "assert_eq", "assert_ne", "assert_matches", "prop_assert", "prop_assert_eq", "prop_assert_ne"}
)
TEST_ATTRS = frozenset({"test", "tokio::test", "rstest", "test_case"})
KNOWN_CFG = frozenset({
    "test", "unix", "windows", "debug_assertions", "miri", "loom", "fuzzing", "doc", "doctest",
    "target_os", "target_family", "target_arch", "target_env", "target_vendor", "target_endian",
    "target_pointer_width", "target_has_atomic", "panic", "feature", "coverage", "coverage_nightly",
    "kani", "proc_macro", "overflow_checks", "clippy", "docsrs",
})
CFG_TOKEN = re.compile(r'\s*(?:[A-Za-z_][A-Za-z0-9_]*|"(?:[^"\\]|\\.)*"|[(),=])')
CRATE_ROOT = re.compile(
    r"(?:src/(?:lib|main)\.rs|build\.rs|src/bin/[^/]+\.rs|src/bin/[^/]+/main\.rs"
    r"|(?:tests|benches|examples)/[^/]+\.rs|(?:tests|benches|examples)/[^/]+/main\.rs)"
)
MANIFEST_PATH = re.compile(r'^\s*path\s*=\s*"([^"]+\.rs)"', re.M)
DECLARED_CFG = re.compile(r"""['"]cfg\(\s*([A-Za-z_][A-Za-z0-9_]*)|rustc-(?:check-)?cfg=(?:cfg\()?([A-Za-z_][A-Za-z0-9_]*)""")
PATH_ARG = re.compile(r'\bpath\s*=\s*"([^"]+)"')
MOD_WORD = re.compile(rb"\bmod\b")
DEAD_CONDITIONS = frozenset({"false", "!true"})


def cfg_value(expr, known, strict, test=False):
    """True, False, or None when the build decides. An undeclared name is False only when strict."""
    tokens = [m.group(0).strip() for m in CFG_TOKEN.finditer(expr)]
    pos = 0

    def predicate():
        nonlocal pos
        name = tokens[pos]
        pos += 1
        if pos < len(tokens) and tokens[pos] == "(":
            pos += 1
            values = []
            while tokens[pos] != ")":
                values.append(predicate())
                if tokens[pos] == ",":
                    pos += 1
            pos += 1
            if name == "any":
                return True if True in values else (False if all(v is False for v in values) else None)
            if name == "all":
                return False if False in values else (True if all(v is True for v in values) else None)
            if name == "not" and len(values) == 1:
                return None if values[0] is None else not values[0]
            return None
        if pos < len(tokens) and tokens[pos] == "=":
            pos += 2
        elif name == "test" and test:
            return True
        return None if name in known or not strict else False

    try:
        return predicate()
    except IndexError:
        return None


class Side:
    """How one revision evaluates cfg: the base is lenient, the head strict."""

    def __init__(self, strict):
        self.strict = strict
        self.known = set(KNOWN_CFG)

    def state(self, cfgs, test=False):
        values = [cfg_value(c, self.known, self.strict, test) for c in cfgs]
        return False if False in values else (True if all(v is True for v in values) else None)


class RustModel:
    def __init__(self, cache_path):
        problem = parser_problem()
        if problem:
            raise EngineUnavailable(problem)
        try:
            import tree_sitter
            import tree_sitter_rust
        except ImportError as error:
            raise EngineUnavailable(f"cannot import the parser ({error})") from None
        self.parser = tree_sitter.Parser(tree_sitter.Language(tree_sitter_rust.language()))
        with open(os.path.abspath(__file__), "rb") as fh:
            self.version = f"{sorted(PINS.items())} {hashlib.sha256(fh.read()).hexdigest()}"
        self.cache_path = cache_path
        self.mods = {}
        self.used = set()
        self.dirty = False
        try:
            with open(cache_path, encoding="utf-8") as fh:
                data = json.load(fh)
            if data.get("version") == self.version:
                self.mods = data["mods"]
        except (OSError, ValueError, KeyError, AttributeError):
            pass

    def save(self):
        mods = self.mods
        if len(mods) > 4 * len(self.used) + 2000:
            mods = {oid: mods[oid] for oid in self.used if oid in mods}
        elif not self.dirty:
            return
        try:
            os.makedirs(os.path.dirname(self.cache_path), exist_ok=True)
            tmp = f"{self.cache_path}.{os.getpid()}.tmp"
            with open(tmp, "w", encoding="utf-8") as fh:
                json.dump({"version": self.version, "mods": mods}, fh)
            os.replace(tmp, self.cache_path)
        except OSError:
            pass

    @staticmethod
    def text(node, src):
        return src[node.start_byte:node.end_byte].decode("utf-8", "replace")

    @staticmethod
    def line(node, src):
        start = src.rfind(b"\n", 0, node.start_byte) + 1
        end = src.find(b"\n", node.start_byte)
        return src[start:end if end >= 0 else len(src)].decode("utf-8", "replace").strip()[:80]

    def attr(self, item, src):
        attr = next((c for c in item.named_children if c.type == "attribute"), None)
        if attr is None or not attr.named_children:
            return "", ""
        args = attr.child_by_field_name("arguments")
        return self.text(attr.named_children[0], src), (self.text(args, src) if args else "")

    def attrs(self, node, src):
        return [(*self.attr(a, src), a) for a in self.leading_attrs(node)]

    def macro_name(self, node, src):
        mac = node.child_by_field_name("macro")
        return self.text(mac, src).rsplit("::", 1)[-1] if mac is not None else ""

    @staticmethod
    def leading_attrs(node):
        out = []
        sib = node.prev_sibling
        while sib is not None and sib.type in ("attribute_item", "line_comment", "block_comment"):
            if sib.type == "attribute_item":
                out.append(sib)
            sib = sib.prev_sibling
        return out[::-1]

    def inner_cfgs(self, container, src):
        found = []
        for c in container.named_children:
            if c.type == "inner_attribute_item":
                name, args = self.attr(c, src)
                if name == "cfg":
                    found.append(args[1:-1])
        return found

    @staticmethod
    def cfgs(attrs):
        return [args[1:-1] for name, args, _ in attrs if name == "cfg"]

    @staticmethod
    def classify(attrs):
        """(test node, ignore node, should_panic) from (path, args, node) attributes."""
        test = ignore = panic = None
        for name, args, node in attrs:
            if name == "ignore" or (name == "cfg_attr" and re.search(r"\bignore\b", args)):
                ignore = node
            elif name == "should_panic":
                panic = (re.sub(r"\s+", "", args), node)
            elif name in TEST_ATTRS or name.endswith("::test"):
                test = node
        return test, ignore, panic

    def assertions(self, node, src, side):
        found = []
        stack = [node]
        while stack:
            cur = stack.pop()
            kind = cur.type
            if kind in ("line_comment", "block_comment", "char_literal", "function_item") or kind.endswith("string_literal"):
                continue
            if kind == "if_expression":
                cond = cur.child_by_field_name("condition")
                if cond is not None and re.sub(r"\s+", "", self.text(cond, src)) in DEAD_CONDITIONS:
                    alt = cur.child_by_field_name("alternative")
                    if alt is not None:
                        stack.append(alt)
                    continue
            if kind == "block":
                off = False
                for child in cur.named_children:
                    if child.type == "attribute_item":
                        name, args = self.attr(child, src)
                        off = off or (name == "cfg" and side.state([args[1:-1]]) is False)
                        continue
                    if not off:
                        stack.append(child)
                    off = False
                    if child.type in ("expression_statement", "return_expression") and (
                            child.type == "return_expression" or child.named_children
                            and child.named_children[0].type == "return_expression"):
                        break
                continue
            if kind == "macro_invocation":
                name = self.macro_name(cur, src)
                tree = next((c for c in cur.children if c.type == "token_tree"), None)
                if name in ASSERT_MACROS and tree is not None:
                    found.append((name + " " + self.norm(tree, src), self.line(cur, src)))
            elif kind == "token_tree":
                kids = cur.children
                for i in range(len(kids) - 2):
                    if (kids[i].type == "identifier" and kids[i + 1].type == "!"
                            and kids[i + 2].type == "token_tree" and self.text(kids[i], src) in ASSERT_MACROS):
                        found.append((self.text(kids[i], src) + " " + self.norm(kids[i + 2], src),
                                      self.line(kids[i], src)))
            stack.extend(cur.children)
        return found

    def norm(self, node, src):
        tokens = []
        stack = [node]
        while stack:
            cur = stack.pop()
            if cur.type in ("line_comment", "block_comment"):
                continue
            if cur.child_count == 0 or cur.type.endswith("string_literal") or cur.type == "char_literal":
                tokens.append(self.text(cur, src))
            else:
                stack.extend(reversed(cur.children))
        return " ".join(t for i, t in enumerate(tokens)
                        if not (t == "," and i + 1 < len(tokens) and tokens[i + 1] in (")", "]", "}")))

    def functions(self, path, src, compiled, side):
        tree = self.parser.parse(src)
        out = []

        def add(name, mod, cfgs, attrs, body, at):
            test, ignore, panic = self.classify(attrs)
            out.append({
                "file": path, "mod": mod, "name": name, "test": test is not None,
                "on": compiled and side.state(cfgs + self.cfgs(attrs), test is not None) is not False,
                "ignore": self.line(ignore, src) if ignore is not None else None,
                "panic": (panic[0], self.line(panic[1], src)) if panic else None,
                "asserts": self.assertions(body, src, side) if body is not None else [],
                "line": self.line(test if test is not None else at, src),
            })

        def walk(container, mod, cfgs):
            cfgs = cfgs + self.inner_cfgs(container, src)
            consts = []
            for c in container.named_children:
                body = c.child_by_field_name("body")
                if c.type in ("const_item", "static_item"):
                    consts.append(c)
                elif c.type == "mod_item" and body is not None:
                    walk(body, mod + "::" + self.text(c.child_by_field_name("name"), src), cfgs + self.cfgs(self.attrs(c, src)))
                elif c.type in ("impl_item", "trait_item") and body is not None:
                    walk(body, mod, cfgs + self.cfgs(self.attrs(c, src)))
                elif c.type == "function_item":
                    add(self.text(c.child_by_field_name("name"), src), mod, cfgs, self.attrs(c, src), body, c)
                elif c.type == "macro_invocation" and self.macro_name(c, src) == "proptest":
                    self.proptest(c, src, mod, cfgs, add)
            for c in consts:
                add("<const>", mod, cfgs, self.attrs(c, src), c, c)

        walk(tree.root_node, "", [])
        return out

    def proptest(self, node, src, mod, cfgs, add):
        tree = next((c for c in node.children if c.type == "token_tree"), None)
        kids = tree.children if tree is not None else []
        for i, k in enumerate(kids[:-1]):
            if self.text(k, src) != "fn" or kids[i + 1].type != "identifier":
                continue
            attrs = []
            j = i - 1
            while j >= 1 and kids[j].type == "token_tree" and self.text(kids[j - 1], src) == "#":
                inner = self.text(kids[j], src)[1:-1].strip()
                name = re.match(r"[A-Za-z_:]*", inner).group(0)
                attrs.insert(0, (name, inner[len(name):].strip(), kids[j - 1]))
                j -= 2
            body = next((x for x in kids[i + 2:] if x.type == "token_tree" and self.text(x, src).startswith("{")), None)
            add(self.text(kids[i + 1], src), mod, cfgs, attrs, body, k)

    def mod_decls(self, src):
        """[inline module path, name, #[path], cfgs, [[cfg_attr predicate, path]]] of each `mod x;`.

        The cfgs stay unevaluated, so the cache does not depend on which cfg names a revision declares.
        """
        tree = self.parser.parse(src)
        out = []
        stack = [(tree.root_node, [], [])]
        while stack:
            container, rel, cfgs = stack.pop()
            cfgs = cfgs + self.inner_cfgs(container, src)
            for c in container.named_children:
                if c.type == "macro_invocation":
                    words = [self.text(k, src) for k in c.children[-1].children] if c.children else []
                    out += [[rel, words[i + 1], None, cfgs, []] for i in range(len(words) - 2)
                            if words[i] == "mod" and words[i + 2] == ";"]
                if c.type != "mod_item":
                    continue
                attrs = self.attrs(c, src)
                name = self.text(c.child_by_field_name("name"), src)
                body = c.child_by_field_name("body")
                if body is not None:
                    stack.append((body, rel + [name], cfgs + self.cfgs(attrs)))
                    continue
                path = next((PATH_ARG.search(f"path = {self.text(n, src).split('=', 1)[-1]}")
                             for a, args, n in attrs if a == "path"), None)
                alternates = []
                for a, args, _ in attrs:
                    found = PATH_ARG.search(args) if a == "cfg_attr" else None
                    if found:
                        alternates.append([args[1:found.start()].rstrip().rstrip(","), found.group(1)])
                out.append([rel, name, path.group(1) if path else None, cfgs + self.cfgs(attrs), alternates])
        return out

    def compiled(self, rev, side):
        """The .rs files of rev that some crate root reaches through `mod` declarations, and all its .rs files."""
        oid = {}
        for line in git("ls-tree", "-r", "-z", rev).split("\0"):
            if not line:
                continue
            meta, path = line.split("\t", 1)
            if path.endswith(".rs") or path.endswith("Cargo.toml"):
                oid[path] = meta.split()[2]
        manifests = [p for p in oid if p == "Cargo.toml" or p.endswith("/Cargo.toml")]
        roots = []
        packages = {os.path.dirname(m) for m in manifests} | {""}
        for path in oid:
            if path.endswith(".rs"):
                for pkg in packages:
                    rel = path[len(pkg) + 1:] if pkg and path.startswith(pkg + "/") else (path if not pkg else None)
                    if rel is not None and CRATE_ROOT.fullmatch(rel):
                        roots.append(path)
        build_scripts = [p for p in oid if p == "build.rs" or p.endswith("/build.rs")]
        for name, body in blobs(rev, manifests + build_scripts).items():
            text = body.decode("utf-8", "replace")
            if name.endswith("Cargo.toml"):
                roots += [os.path.normpath(os.path.join(os.path.dirname(name), m)) for m in MANIFEST_PATH.findall(text)]
            side.known.update(a or b for a, b in DECLARED_CFG.findall(text))
        missing = [p for p in oid if p.endswith(".rs") and oid[p] not in self.mods]
        for path, body in blobs(rev, missing).items():
            self.mods[oid[path]] = self.mod_decls(body) if MOD_WORD.search(body) else []
            self.dirty = True
        seen, mod_rs = set(), set()
        todo = [(r, True) for r in roots]
        while todo:
            path, is_root = todo.pop()
            if path in seen or path not in oid:
                continue
            seen.add(path)
            self.used.add(oid[path])
            folder = os.path.dirname(path)
            stem = os.path.basename(path)[:-3]
            base = folder if (is_root or stem == "mod" or path in mod_rs) else os.path.join(folder, stem)
            for rel, name, path_attr, cfgs, alternates in self.mods.get(oid[path], []):
                if side.state(cfgs) is False:
                    continue
                inner = os.path.join(base, *rel)
                paths = [path_attr]
                for predicate, alternate in alternates:
                    value = side.state([predicate])
                    if value is True:
                        paths = [alternate]
                    elif value is None:
                        paths.append(alternate)
                for target in paths:
                    if target is None:
                        todo += [(os.path.join(inner, name + ".rs"), False), (os.path.join(inner, name, "mod.rs"), False)]
                        continue
                    target = os.path.normpath(os.path.join(inner if rel else folder, target))
                    mod_rs.add(target)
                    todo.append((target, False))
        return seen, {p for p in oid if p.endswith(".rs")}


def blobs(rev, paths):
    if not paths:
        return {}
    raw = subprocess.run(
        ["git", "--no-optional-locks", "cat-file", "--batch"],
        input="".join(f"{rev}:{p}\n" for p in paths).encode("utf-8"),
        capture_output=True,
        check=True,
    ).stdout
    out, pos = {}, 0
    for path in paths:
        newline = raw.index(b"\n", pos)
        header = raw[pos:newline].split()
        if header[-1] == b"missing" or len(header) < 3:
            pos = newline + 1
            continue
        size = int(header[2])
        out[path] = raw[newline + 1:newline + 1 + size]
        pos = newline + 1 + size + 1
    return out


def worktree_rev():
    stash = subprocess.run(
        ["git", "--no-optional-locks", "-c", "user.name=test-integrity", "-c", "user.email=test-integrity@localhost",
         "stash", "create"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    return stash or "HEAD"


def parse_rust_findings(since):
    """Compare Rust functions at the merge base and the working tree; return (findings, uncompiled base files)."""
    model = RustModel(os.path.join(venv_dir(), "mods-cache.json"))
    head = worktree_rev()
    changed = [p for p in git("diff", "--name-only", "-z", "--no-renames", since, head, "--", "*.rs").split("\0") if p]
    base_side, head_side = Side(strict=False), Side(strict=True)
    base_on, base_files = model.compiled(since, base_side)
    head_on, head_files = model.compiled(head, head_side)
    model.save()
    files = sorted(set(changed) | {p for p in (base_on ^ head_on) if p in head_files})
    old = [f for path, src in blobs(since, files).items() for f in model.functions(path, src, path in base_on, base_side)]
    new = [f for path, src in blobs(head, files).items() for f in model.functions(path, src, path in head_on, head_side)]
    pairs, left = [], list(new)
    for key in (lambda f: (f["file"], f["mod"], f["name"]), lambda f: (f["name"], f["test"]) if f["name"] != "<const>" else id(f)):
        unmatched = []
        for f in old:
            match = next((g for g in left if key(g) == key(f)), None)
            if match is None:
                unmatched.append(f)
            else:
                left.remove(match)
                pairs.append((f, match))
        old = unmatched
    out = []
    added = [a for g in left if g["on"] for a, _ in g["asserts"]]
    for f in old:
        if f["on"]:
            if f["test"]:
                out.append(finding("removed_test", f["file"], f["line"]))
            for assertion, line in f["asserts"]:
                if assertion in added:
                    added.remove(assertion)
                else:
                    out.append(finding("removed_assertion", f["file"], line))
    for f, g in pairs:
        if not f["on"]:
            continue
        if not g["on"] or (f["test"] and not g["test"]):
            if f["test"]:
                out.append(finding("removed_test", f["file"], f["line"]))
            if not g["on"]:
                out += [finding("removed_assertion", f["file"], line) for _, line in f["asserts"] if not f["test"]]
                continue
        if g["ignore"] and not f["ignore"]:
            out.append(finding("new_ignore_marker", g["file"], g["ignore"]))
        if f["panic"] and (g["panic"] or ("",))[0] != f["panic"][0]:
            out.append(finding("removed_assertion", f["file"], f["panic"][1]))
        remaining = [a for a, _ in g["asserts"]]
        for assertion, line in f["asserts"]:
            if assertion in remaining:
                remaining.remove(assertion)
            else:
                out.append(finding("removed_assertion", f["file"], line))
    return out, base_files - base_on


@contextlib.contextmanager
def time_limit(seconds):
    if seconds is None or not hasattr(signal, "setitimer"):
        yield
        return
    if seconds <= 0:
        raise ParseTimeout("timed out: no time left before the deadline")

    def expire(*_):
        raise ParseTimeout(f"timed out after {seconds:.2f}s")

    previous = signal.signal(signal.SIGALRM, expire)
    signal.setitimer(signal.ITIMER_REAL, seconds)
    try:
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


ENGINES = ("auto", "text", "parse", "both")
DEADLINE_MARGIN = 0.25


def as_json(found):
    return None if found is None else [{"kind": kind, "path": path, "detail": detail} for _, kind, path, detail in found]


def diff(base, json_path=None, engine="auto", deadline=None, require_parse=False):
    start = time.monotonic()
    since = git("merge-base", base, "HEAD").strip()
    head = git("rev-parse", "HEAD").strip()
    files = file_findings(since)
    text = None if engine == "parse" else files + text_rust_findings(since)
    parse = warning = None
    if engine != "text":
        try:
            with time_limit(None if deadline is None else deadline - (time.monotonic() - start) - DEADLINE_MARGIN):
                rust, uncompiled = parse_rust_findings(since)
            parse = [f for f in files if not (f[1] in ("deleted_test_file", "renamed_test_file")
                                              and f[2] in uncompiled)] + rust
        except EngineUnavailable as problem:
            warning = f"parse engine unavailable: {problem}; create it with `python3 -I -B scripts/test-integrity.py setup`"
        except ParseTimeout as problem:
            warning = f"parse engine {problem}"
        except Exception as problem:
            if engine == "parse":
                raise
            warning = f"parse engine failed: {type(problem).__name__}: {problem}"
        if warning and (engine == "parse" or require_parse):
            print(f"test-integrity: {warning}", file=sys.stderr)
            return 2
        if warning:
            warning += "; text engine only"
    text_keys = [f[1:] for f in text or []]
    parse_keys = [f[1:] for f in parse or []]
    disagreements = [] if parse is None or text is None else (
        [("text_only", f) for f in text if f[1:] not in parse_keys]
        + [("parse_only", f) for f in parse if f[1:] not in text_keys])
    if engine == "parse":
        used, findings = "parse", parse
    elif parse is None:
        used, findings = "text", text
    else:
        used, findings = "text+parse", text + [f for kind, f in disagreements if kind == "parse_only"]
    if json_path is not None:
        payload = {"base": since, "head": head, "findings": as_json(findings)}
        if engine == "both":
            payload.update({
                "engine": used, "parse_verdict": as_json(parse), "text_verdict": as_json(text),
                "disagreements": [{"type": kind, "finding": as_json([f])[0]} for kind, f in disagreements],
            })
        if warning:
            payload["engine_warning"] = warning
        with open(json_path, "w", encoding="utf-8") as fh:
            fh.write(json.dumps(payload) + "\n")
    for line, _, _, _ in findings:
        print(f"test-integrity: {line}")
    if not findings:
        print(f"test-integrity: no test, assertion, golden file or test selection removed or weakened since {since[:10]}")
    if engine == "both" and disagreements is not None and parse is not None:
        only = {kind: sum(k == kind for k, _ in disagreements) for kind in ("text_only", "parse_only")}
        print(f"test-integrity: findings by engine: parse {len(parse)}, text {len(text)}; "
              f"text only {only['text_only']}, parse only {only['parse_only']}")
    if used == "text+parse":
        print("test-integrity: engine: text+parse (the parse engine only adds findings)")
    else:
        print(f"test-integrity: engine: {used}" + (f" ({warning})" if warning else ""))
    return 1 if findings else 0


def format_fenced_block(text, info="text"):
    max_run = max((len(m.group(0)) for m in re.finditer(r"`+", text)), default=0)
    fence = "`" * max(3, max_run + 1)
    body = text if not text or text.endswith("\n") else text + "\n"
    return f"{fence}{info}\n{body}{fence}\n"


def fence_file(path):
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError as error:
        print(f"test-integrity: cannot read {path}: {error}", file=sys.stderr)
        return 2
    sys.stdout.write(format_fenced_block(text))
    return 0


def parse_merge_group_pr(head_ref):
    match = MERGE_GROUP_PR.match(head_ref.strip())
    return int(match.group(1)) if match else None


def flatten_reviews(data):
    if not isinstance(data, list):
        raise ValueError("reviews payload must be a JSON array")
    flat = []
    for item in data:
        if isinstance(item, list):
            flat.extend(item)
        else:
            flat.append(item)
    return flat


def approving_humans(reviews, head_sha, author):
    target_sha = head_sha.strip().lower()
    author_lower = author.strip().lower()
    if not HEX_SHA.match(target_sha) or not author_lower:
        return []
    latest = {}
    for review in flatten_reviews(reviews):
        if not isinstance(review, dict):
            continue
        if (review.get("commit_id") or "").strip().lower() != target_sha:
            continue
        user = review.get("user")
        if not isinstance(user, dict) or user.get("type") != "User":
            continue
        association = (review.get("author_association") or "").strip().upper()
        if association not in APPROVER_ASSOCIATIONS:
            continue
        login = (user.get("login") or "").strip()
        if not login or login.lower() == author_lower or login.lower().endswith("[bot]"):
            continue
        state = (review.get("state") or "").upper()
        if state in ("APPROVED", "CHANGES_REQUESTED", "DISMISSED"):
            latest[login.lower()] = (login, state)
    return sorted(login for login, state in latest.values() if state == "APPROVED")


def parse_diff_args(args):
    base = "origin/main"
    json_path = None
    engine = "auto"
    deadline = None
    require_parse = os.environ.get("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE") == "1"
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--json" and index + 1 < len(args):
            json_path = args[index + 1]
            index += 2
        elif flag == "--engine" and index + 1 < len(args) and args[index + 1] in ENGINES:
            engine = args[index + 1]
            index += 2
        elif flag == "--deadline" and index + 1 < len(args) and re.fullmatch(r"\d+(\.\d+)?", args[index + 1]):
            deadline = float(args[index + 1])
            index += 2
        elif flag == "--require-parse":
            require_parse = True
            index += 1
        else:
            return None
    return base, json_path, engine, deadline, require_parse


def parse_approval_args(args):
    head_sha = None
    author = None
    reviews_path = None
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--head-sha" and index + 1 < len(args):
            head_sha = args[index + 1]
            index += 2
        elif flag == "--author" and index + 1 < len(args):
            author = args[index + 1]
            index += 2
        elif flag == "--reviews-json" and index + 1 < len(args):
            reviews_path = args[index + 1]
            index += 2
        else:
            return None
    if not head_sha or not author or not reviews_path:
        return None
    if not HEX_SHA.match(head_sha.strip().lower()):
        return None
    return head_sha.strip().lower(), author.strip(), reviews_path


def check_approval(head_sha, author, reviews_path):
    try:
        reviews = json.loads(open(reviews_path, encoding="utf-8").read())
        approvers = approving_humans(reviews, head_sha, author)
    except (OSError, ValueError) as error:
        print(f"test-integrity: cannot evaluate reviews in {reviews_path}: {error}", file=sys.stderr)
        return 2
    if approvers:
        print(f"test-integrity: approved on {head_sha[:10]} by {', '.join(approvers)}")
        return 0
    print(f"test-integrity: no human approval on {head_sha[:10]}")
    return 1


def parse_merge_group_args(args):
    if not args or args[0].startswith("--"):
        return None
    head_ref = args[0]
    base = None
    head = "HEAD"
    index = 1
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--head" and index + 1 < len(args):
            head = args[index + 1]
            index += 2
        else:
            return None
    return head_ref, base, head


def check_merge_group_pr(head_ref, base=None, head="HEAD"):
    pr = parse_merge_group_pr(head_ref)
    if pr is None:
        print(f"test-integrity: merge_group ref names no pull request: {head_ref}", file=sys.stderr)
        return 1
    if base is not None:
        try:
            commits = [
                line
                for line in git("rev-list", "--first-parent", f"{base}..{head}").splitlines()
                if line.strip()
            ]
        except subprocess.CalledProcessError as error:
            detail = (error.stderr or str(error)).strip()
            print(
                f"test-integrity: cannot inspect merge_group commits {base}..{head}: {detail}",
                file=sys.stderr,
            )
            return 1
        if len(commits) > 1:
            print(
                f"test-integrity: merge_group contains {len(commits)} pull requests "
                f"between {base[:10]} and {head[:10]}; only single-PR merge groups are supported",
                file=sys.stderr,
            )
            return 1
        if not commits:
            print(
                f"test-integrity: merge_group contains no commits between {base[:10]} and {head[:10]}",
                file=sys.stderr,
            )
            return 1
    print(pr)
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "counts":
        summaries = int(argv[argv.index("--summaries") + 1]) if "--summaries" in argv else None
        return counts(argv[1], summaries)
    if argv and argv[0] == "diff":
        parsed = parse_diff_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        if parsed[2] != "text":
            reexec_into_venv(argv)
        return diff(*parsed)
    if argv == ["setup"]:
        return setup()
    if len(argv) == 2 and argv[0] == "fence":
        return fence_file(argv[1])
    if argv and argv[0] == "approval":
        parsed = parse_approval_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_approval(*parsed)
    if argv and argv[0] == "merge-group-pr":
        parsed = parse_merge_group_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_merge_group_pr(*parsed)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
