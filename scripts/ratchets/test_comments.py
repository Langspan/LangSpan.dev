"""Unit tests of the comment ratchet.

    python3 -I -B scripts/ratchets/test_comments.py
"""
import os
import re
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, git, ratchets  # noqa: E402 imported after the sys.path insert above


class Comments(unittest.TestCase):
    """The comment ratchet counts comment lines of tracked source per language."""

    BASE = {
        "src/a.rs": "//! Crate doc.\n/// Item doc.\nfn a() {}\n// plain\n",
        "web/app.js": "let a = 1; // trailing\n",
        "web/app.mjs": "/* one\n   two */\nexport {};\n",
        "web/app.ts": "// ts\nlet a = 1;\n",
        "tools/run.py": "#!/usr/bin/env python3\n# py\nx = 1\n",
        "tools/run.sh": "#!/bin/sh\n# sh\necho hi\n",
        "web/page.html": "<p>// text</p>\n<script>\n// inline\nlet a = 1;\n</script>\n",
    }
    CAPS = "rs\t1\nrs-doc\t2\njs\t1\nmjs\t2\nts\t1\npy\t1\nsh\t1\nhtml\t1\n"

    def setUp(self):
        self.ws = Workspace(self)
        for path, text in self.BASE.items():
            self.ws.write(path, text)
        self.ws.write(ratchets.COMMENTS, self.CAPS)
        git(self.ws.root, "init", "-q")
        git(self.ws.root, "add", "-A")
        git(self.ws.root, "commit", "-q", "-m", "base")

    def counted(self, path, text):
        return ratchets.comment_lines(path, text)

    def test_the_base_counts_each_language_and_rust_docs_apart(self):
        self.assertEqual(ratchets.comment_counts(self.ws.root),
                         {"rs": 1, "rs-doc": 2, "js": 1, "mjs": 2, "ts": 1, "py": 1, "sh": 1, "html": 1})
        self.assertEqual(self.ws.check(), ([], []))

    def test_an_html_pages_inline_script_comments_count_and_its_markup_does_not(self):
        page = ("<!-- markup -->\n<p>// text /* text */</p>\n<script src=\"a.js\"></script>\n"
                "<script>\nconst u = '// not';\n/* one\n   two */\nf(); // trailing\n</script>\n"
                "<style>/* css */</style>\n<script type=\"module\">\n// module\n</script>\n")
        self.assertEqual(self.counted("a.html", page),
                         [(6, "html"), (7, "html"), (8, "html"), (12, "html")])
        self.ws.write("web/page.html", self.BASE["web/page.html"].replace("let a", "// more\nlet a"))
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("html: 2 comment lines, cap 1; 1 new comment lines in web/page.html:4", failures[0])

    def test_a_new_plain_comment_fails_naming_its_line_and_the_fix(self):
        self.ws.write("src/a.rs", self.BASE["src/a.rs"] + "fn b() {\n    // explain b\n}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("1 new comment lines in src/a.rs:6", failures[0])
        self.assertIn("rs: 2 comment lines, cap 1", failures[0])
        self.assertIn("say it in code instead", failures[0])
        self.assertIn("a type that makes the wrong state unrepresentable", failures[0])
        self.assertIn("Allowed: // SAFETY:, // layer: markers, license headers, tool directives with a reason", failures[0])

    def test_a_committed_new_comment_is_named_by_its_file(self):
        self.ws.write("tools/run.sh", self.BASE["tools/run.sh"] + "# more\n# and more\n")
        git(self.ws.root, "commit", "-q", "-am", "more")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("2 new comment lines; most are in tools/run.sh (3)", failures[0])

    def test_rust_attributes_are_not_comments(self):
        self.assertEqual(self.counted("a.rs", "#![allow(x)]\n#[derive(Debug)]\nstruct A;\n"), [])
        self.assertEqual(self.counted("a.rs", "//// four\n/** block\n doc */\n"),
                         [(1, "rs"), (2, "rs-doc"), (3, "rs-doc")])

    def test_allowed_markers_are_not_counted(self):
        allowed = {
            "a.rs": "// SPDX-License-Identifier: MIT\n// layer: application\n// SAFETY: the index is checked\n"
                    "// above, so this read is in bounds.\n// INVARIANT: asserts 50 ms timeout fires\nunsafe { x() }\n",
            "a.js": "// eslint-disable-next-line no-eval -- the input is a constant\neval('1');\n",
            "a.ts": "/* eslint-disable no-console -- a CLI prints */\nconsole.log(1);\n",
            "a.py": "#!/usr/bin/env python3\nimport x  # noqa: E402  the path is set above\n"
                    "y = z  # type: ignore[attr-defined]\n",
            "a.sh": "#!/bin/sh\n# shellcheck disable=SC2086 # words split on purpose\necho $x\n",
        }
        for path, text in allowed.items():
            with self.subTest(path=path):
                self.assertEqual(self.counted(path, text), [])

    def test_a_tool_directive_without_a_reason_counts(self):
        bare = {
            "a.rs": "// INVARIANT:\n",
            "a.js": "// eslint-disable-next-line no-eval\n",
            "a.py": "import x  # noqa: E402\n",
            "a.sh": "# shellcheck disable=SC2086\n",
        }
        for path, text in bare.items():
            with self.subTest(path=path):
                self.assertEqual(len(self.counted(path, text)), 1)

    def test_comment_text_inside_a_string_is_not_counted(self):
        strings = {
            "a.rs": 'let a = "// not";\nlet b = r#"/* not */"#;\nlet c = \'/\';\n',
            "a.js": "const a = '// not';\nconst b = `/* ${x} // not */`;\nconst r = /\\/\\//;\n"
                    "if (/[/]'/.test(s)) f('// not');\nif (/^\\s+\"/.test(s)) f(\"// not\");\n",
            "a.py": 'a = "# not"\nb = """\n# not\n"""\n',
            "a.sh": "echo \"# not\" '# not' $# ${#x}\ncat <<EOF\n# not\nEOF\n",
        }
        for path, text in strings.items():
            with self.subTest(path=path):
                self.assertEqual(self.counted(path, text), [])

    def test_html_scripts_are_whole_script_elements_and_splice_markers_are_allowed(self):
        cases = {
            "another element named script-x": ("<script-x>\n// not a script\n</script-x>\n<script>\nf();\n</script>\n", []),
            "a last script without its closing tag": ("<p>x</p>\n<script>\nf();\n// unclosed\n", [(4, "html")]),
            "the page's splice markers": ("<script>\n/*langspan:live-model*/\n/*langspan:demo-scenes*/\n</script>\n", []),
            "prose after a marker-like word": ("<script>\n/* langspan: prose after it */\n</script>\n", [(2, "html")]),
        }
        for name, (page, want) in cases.items():
            with self.subTest(name):
                self.assertEqual(self.counted("a.html", page), want)

    def test_a_splice_marker_is_allowed_only_in_html_and_only_for_a_spliced_name(self):
        cases = {
            "a.js": ("/*langspan:live-model*/\n", [(1, "js")]),
            "a.rs": ("/*langspan:anything*/\nfn f() {}\n", [(1, "rs")]),
            "a.py": ("# langspan:x*/\n", [(1, "py")]),
            "a.html": ("<script>\n/*langspan:not-a-part*/\n/*langspan:live-model*/\n</script>\n", [(2, "html")]),
            "b.html": ("<script>\n/*x /*langspan:live-model*/\n</script>\n", [(2, "html")]),
        }
        for path, (text, want) in cases.items():
            with self.subTest(path):
                self.assertEqual(self.counted(path, text), want)

    def test_a_spliced_name_with_digits_is_a_marker(self):
        page = "<script>\n/*langspan:view2*/\n/*langspan:view3*/\n</script>\n"
        comments_mod = sys.modules[ratchets.comment_lines.__module__]
        original = comments_mod.SPLICE_MARKERS
        comments_mod.SPLICE_MARKERS = original | {"view2"}
        try:
            self.assertEqual(self.counted("a.html", page), [(3, "html")])
        finally:
            comments_mod.SPLICE_MARKERS = original

    @staticmethod
    def spliced_names(source):
        names = set(re.findall(r'part!\(\s*"([a-z0-9-]+)"', source))
        return names | set(re.findall(r'"/\*langspan:([a-z0-9-]+)\*/"', source))

    def test_the_splice_names_are_read_from_wrapped_calls_and_names_with_digits(self):
        source = 'part!("live-model", "a.js"),\n    part!(\n        "view2",\n        "b.js",\n    ),\nconst M: &str = "/*langspan:demo-3*/";\n'
        self.assertEqual(self.spliced_names(source), {"live-model", "view2", "demo-3"})

    def test_the_splice_markers_are_the_ones_the_dashboard_splices(self):
        with open(os.path.join(os.path.dirname(os.path.dirname(HERE)), "src", "dashboard.rs"), encoding="utf-8") as f:
            source = f.read()
        self.assertEqual(set(ratchets.SPLICE_MARKERS), self.spliced_names(source))

    def test_a_division_is_not_a_regex_literal(self):
        self.assertEqual(self.counted("a.js", "const h = w / 2; // half\nconst q = (a) / b / c;\n"),
                         [(1, "js")])

    def test_fixture_and_untracked_files_are_not_counted(self):
        self.ws.write("tests/fixtures/x.rs", "// fixture\n")
        self.ws.write("docs/evidence/x/capture.sh", "# evidence\n")
        git(self.ws.root, "add", "-A")
        self.ws.write("src/untracked.rs", "// untracked\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_removing_a_comment_tightens_the_cap_and_never_raises_it(self):
        self.ws.write("tools/run.py", "#!/usr/bin/env python3\nx = 1\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1)
        self.assertIn(f"py: 0 comment lines, cap 1; run `python3 -I -B scripts/ratchets.py "
                      f"--tighten {ratchets.COMMENTS}`", improvements[0])
        self.ws.tighten(ratchets.COMMENTS)
        with open(os.path.join(self.ws.root, ratchets.COMMENTS), encoding="utf-8") as f:
            self.assertIn("py\t0\n", f.read())
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("tools/run.py", "# back\nx = 1\n")
        self.ws.tighten(ratchets.COMMENTS)
        with open(os.path.join(self.ws.root, ratchets.COMMENTS), encoding="utf-8") as f:
            self.assertIn("py\t0\n", f.read())
        self.assertEqual(len(self.ws.check()[0]), 1)

    def test_without_a_caps_file_comments_are_not_measured(self):
        self.ws.remove(ratchets.COMMENTS)
        self.ws.write("src/a.rs", "// anything\n" * 5)
        self.assertEqual(self.ws.check(), ([], []))


if __name__ == "__main__":
    unittest.main()
