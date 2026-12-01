"""Owned source footprint at a Git revision. See docs/evidence/hot-path/contract.md."""
import collections
import json
from pathlib import PurePosixPath
import re
import subprocess
import sys

from tree_sitter import Language, Parser
import tree_sitter_rust

RUST = re.compile(r"^(src/|crates/[^/]+/src/).*\.rs$")
TEST_MODULES = {
    "src/cli/conformance/tests.rs", "src/cli/run/option_matrix.rs",
    "src/cli/run/option_table.rs", "src/hook/briefing_text.rs",
    "src/hook/code_briefing_text.rs", "src/hook/placed_briefing.rs",
}
SHIP = {
    "scripts/install.sh", "scripts/homebrew-formula.sh", "packaging/homebrew/langspan.rb.template",
    "packaging/homebrew/render-formula.sh", ".claude-plugin/marketplace.json",
    "packaging/npm/package.json", "clients/typescript/package.json",
    "packaging/npm/bin/langspan.js", "packaging/npm/install.js", "crates/langspan-core/conflict-table.txt",
}
CODE = {".rs", ".ts", ".js", ".py", ".sh", ".c", ".mjs", ".tla", ".ps1", ".css", ".html"}
PARSER = Parser(Language(tree_sitter_rust.language()))


def test_lines(source):
    """Attribute and item occupy the same physical lines only once."""
    root = PARSER.parse(source).root_node
    removed = set()

    def visit(parent):
        attrs = []
        for child in parent.named_children:
            if child.type == "attribute_item":
                attrs.append(child)
                continue
            if child.type in {"line_comment", "block_comment"}:
                continue
            if any(re.match(rb"#\[cfg\((?:test\)|all\(test,)", re.sub(rb"\s+", b"", attr.text))
                   for attr in attrs):
                removed.update(range(attrs[0].start_point.row, child.end_point.row + 1))
            elif child.type in {"mod_item", "impl_item", "trait_item", "function_item",
                                "declaration_list", "block", "foreign_mod_item"}:
                visit(child)
            attrs.clear()

    visit(root)
    return len(removed)


def classify(path):
    if RUST.match(path):
        if path in TEST_MODULES or path.endswith("_tests.rs") or "/tests/" in path:
            return "verification"
        return "mixed_rust"
    if (path in SHIP or path.startswith(("src/", "clients/typescript/src/", "packaging/claude-code-plugin/"))):
        return "production"
    parts = PurePosixPath(path)
    if ("fixtures" not in parts.parts and parts.suffix in CODE
            and ("tests" in parts.parts or "test" in parts.parts
                 or parts.parts[0] in {"benchmarks", "fuzz", "proptest-regressions"}
                 or path.startswith("docs/evidence/"))):
        return "verification"
    if parts.parts[0] in {"scripts", ".github", "packaging"} and parts.suffix in CODE:
        return "tooling"
    return "other"


def main(revision):
    sha = subprocess.check_output(["git", "rev-parse", "--verify", revision + "^{commit}"], text=True).strip()
    tree = subprocess.check_output(["git", "ls-tree", "-rz", sha]).split(b"\0")
    totals = collections.Counter()
    files = collections.Counter()
    with subprocess.Popen(["git", "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as blobs:
        for entry in filter(None, tree):
            meta, path = entry.split(b"\t", 1)
            path = path.decode()
            group = classify(path)
            files[group] += 1
            if group == "other":
                continue
            blobs.stdin.write(meta.split()[2] + b"\n")
            blobs.stdin.flush()
            size = int(blobs.stdout.readline().split()[2])
            data = blobs.stdout.read(size)
            assert len(data) == size and blobs.stdout.read(1) == b"\n"
            # Match wc -l exactly, including files with no final newline.
            n = data.count(b"\n")
            if RUST.match(path) and "/tests/" not in path:
                totals["original_rust_series"] += n
            if group == "mixed_rust":
                verified = test_lines(data)
                totals["verification"] += verified
                totals["inline_test_lines"] += verified
                totals["production"] += n - verified
            else:
                totals[group] += n
        blobs.stdin.close()
    print(json.dumps({"revision": sha, "physical_lines": totals, "tracked_files": files}, indent=2))


if __name__ == "__main__":
    main(sys.argv[1])
