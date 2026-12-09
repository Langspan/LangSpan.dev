"""The round-3 `scripts/test-integrity.py diff` cases, run on the parse engine.

    python3 -I -B scripts/ratchets/test_test_integrity.py

The parse engine needs its venv (`python3 -I -B scripts/test-integrity.py
setup`); without it the diff cases skip.
"""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "test-integrity.py"


def parse_venv():
    common = subprocess.run(
        ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
        cwd=SCRIPT.parent,
        capture_output=True,
        text=True,
        check=False,
    ).stdout.strip()
    venv = Path(os.environ.get("LANGSPAN_TEST_INTEGRITY_VENV") or Path(common) / "langspan" / "test-integrity-venv")
    return venv if common and (venv / "bin" / "python").exists() else None


VENV = parse_venv()
ENGINE = "parse"
A2 = "    assert!(x());\n    assert_eq!(a, b);\n"
SUPPORT = {"tests/it.rs": "mod support;\n", "tests/support/mod.rs": "pub mod a;\npub mod b;\n"}


def rust_test(name, body):
    return f"#[test]\nfn {name}() {{\n{body}}}\n"


def git(repo, *args):
    subprocess.run(
        [
            "git",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            *args,
        ],
        cwd=repo,
        check=True,
        capture_output=True,
    )


def run_diff(base_files, head_files, venv=None, both=False):
    with tempfile.TemporaryDirectory() as td:
        repo = Path(td)
        git(repo, "init", "-q", "-b", "main")
        for rel, content in base_files.items():
            path = repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        git(repo, "add", "-A")
        git(repo, "commit", "-qm", "base")
        git(repo, "tag", "base")
        for rel in base_files:
            if rel not in head_files:
                (repo / rel).unlink()
        for rel, content in head_files.items():
            path = repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        git(repo, "add", "-A")
        git(repo, "commit", "-qm", "head")
        env = {**os.environ, "PAGER": "cat", "GIT_PAGER": "cat", "LANGSPAN_TEST_INTEGRITY_VENV": str(venv or VENV)}
        engine = ["--engine", "both", "--json", str(repo / "out.json")] if both else ["--engine", ENGINE]
        res = subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), "diff", "--base", "base", *engine],
            cwd=repo,
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )
        if both:
            res.data = json.loads((repo / "out.json").read_text(encoding="utf-8"))
        return res


def verdicts(base_files, head_files, venv=None):
    """(union, parse, text) finding counts from --engine both."""
    data = run_diff(base_files, head_files, venv, both=True).data
    return len(data["findings"]), len(data["parse_verdict"]), len(data["text_verdict"])


T2 = "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n    assert!(x > 0);\n}\n"
NEXTEST = """[[profile.default.overrides]]
filter = "test(/(^|::)slow_/)"

[profile.ci-fast]
default-filter = '''
kind(lib) - test(/(^|::)slow_/)
'''

[[profile.default.scripts]]
filter = "binary(=docs) & test(/^the_(docs_lead_|threat_model_)/)"
"""
CHECK_CFG = '[package]\nname = "p"\nversion = "0.1.0"\n[lints.rust]\nunexpected_cfgs = {{ level = "warn", check-cfg = [\n{}] }}\n'
CACHE_BASE = {"src/lib.rs": "#[cfg(foo)]\nmod t;\n", "src/t.rs": "#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n"}
CACHE_HEAD = {"src/lib.rs": "#[cfg(foo)]\nmod t;\n", "src/t.rs": "// gone\n"}


@unittest.skipIf(VENV is None, "no parse engine venv; run `python3 -I -B scripts/test-integrity.py setup`")
class TestIntegrityDiff(unittest.TestCase):
    def assert_clean(self, base_files, head_files):
        res = run_diff(base_files, head_files)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertIn("no test, assertion, golden file or test selection removed or weakened", res.stdout)

    def assert_flagged(self, base_files, head_files, expected_text):
        res = run_diff(base_files, head_files)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn(expected_text, res.stdout)

    def test_move_rust_test_with_asserts_to_other_file_is_clean(self):
        self.assert_clean(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("m", A2)},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": rust_test("m", A2)},
        )

    def test_move_python_test_between_files_is_clean(self):
        py_a = "import unittest\nclass A(unittest.TestCase):\n    def test_keep(self):\n        self.assertEqual(1, 1)\n    def test_move(self):\n        self.assertEqual(2, 2)\n"
        py_a_after = "import unittest\nclass A(unittest.TestCase):\n    def test_keep(self):\n        self.assertEqual(1, 1)\n"
        py_b = "import unittest\nclass B(unittest.TestCase):\n    def test_move(self):\n        self.assertEqual(2, 2)\n"
        self.assert_clean(
            {"scripts/ratchets/test_a.py": py_a},
            {"scripts/ratchets/test_a.py": py_a_after, "scripts/ratchets/test_b.py": py_b},
        )

    def test_reformat_assert_single_to_multiline_is_clean(self):
        self.assert_clean(
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n")},
            {"tests/a.rs": rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
        )

    def test_reformat_assert_multiline_to_single_is_clean(self):
        self.assert_clean(
            {"tests/a.rs": rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n")},
        )

    def test_move_helper_asserts_between_support_files_is_clean(self):
        self.assert_clean(
            {"tests/it.rs": "mod support;\n", "tests/support/mod.rs": "pub fn h1(o: bool) { assert!(o); }\npub fn h2(o: bool) { assert!(o); }\n"},
            {
                "tests/it.rs": "mod support;\n",
                "tests/support/mod.rs": "pub mod x;\n",
                "tests/support/x.rs": "pub fn h1(o: bool) { assert!(o); }\npub fn h2(o: bool) {\n    assert!(o);\n}\n",
            },
        )
        arm = "pub fn wait(r: Result<(), &str>) {\n    match r {\n        Ok(()) => (),\n        Err(e) => assert!(\n            e.is_empty(),\n            \"{e}\"\n        ),\n    }\n}\n"
        self.assert_clean(
            {"tests/it.rs": "mod support;\n", "tests/support/mod.rs": arm},
            {"tests/it.rs": "mod support;\n", "tests/support/mod.rs": "pub mod waits;\n", "tests/support/waits.rs": arm},
        )

    def test_move_proptest_block_intact_is_clean(self):
        block = "proptest! {\n    #[test]\n    fn p(x in 0..3u8) {\n        prop_assert!(x < 3);\n    }\n}\n"
        self.assert_clean(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + block},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": block},
        )

    def test_delete_only_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n")},
            {"tests/a.rs": rust_test("t", "    let _ = 1;\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_remove_one_of_two_asserts_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", A2)},
            {"tests/a.rs": rust_test("t", "    assert!(x());\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_multiline_assert_modified_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, c);\n")},
            "removed assertion in tests/a.rs: assert_eq!(",
        )

    def test_rename_in_place_and_drop_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("old_name", A2)},
            {"tests/a.rs": rust_test("new_name", "    assert!(x());\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_rename_in_place_and_drop_all_asserts_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("old_name", "    assert_eq!(a, b);\n")},
            {"tests/a.rs": rust_test("new_name", "    let _ = (a, b);\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_move_test_and_rename_does_not_cancel_removed_test(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("old_t", "    assert!(x());\n")},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": rust_test("new_t", "    assert!(x());\n")},
            "removed test in tests/a.rs: #[test]",
        )

    def test_move_test_to_other_file_and_drop_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("m", A2)},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": rust_test("m", "    assert!(x());\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_rename_test_file_and_drop_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("m", A2)},
            {"tests/z.rs": rust_test("m", "    assert!(x());\n")},
            "renamed test file: tests/a.rs -> tests/z.rs",
        )

    def test_assert_to_debug_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert!(x());\n")},
            {"tests/a.rs": rust_test("t", "    debug_assert!(x());\n")},
            "removed assertion in tests/a.rs: assert!(x());",
        )

    def test_assert_eq_replaced_by_assert_true_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n")},
            {"tests/a.rs": rust_test("t", "    assert!(true);\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_delete_test_fn_while_diff_keeps_test_attr_flags(self):
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn a() {\n    assert!(p());\n}\n#[test]\nfn b() {\n    assert!(q());\n}\n"},
            {"tests/a.rs": "#[test]\nfn b() {\n    assert!(q());\n}\n"},
            "removed test in tests/a.rs: #[test]",
        )

    def test_delete_fn_body_retargeting_attr_flags(self):
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn a() {\n    assert!(p());\n}\nfn helper() {}\n"},
            {"tests/a.rs": "#[test]\nfn helper() {}\n"},
            "removed assertion in tests/a.rs: assert!(p());",
        )

    def test_one_line_test_deleted_or_weakened_flags(self):
        self.assert_flagged(
            {"tests/a.rs": "#[test] fn a() { assert!(p()); }\n#[test] fn b() { assert!(q()); }\n"},
            {"tests/a.rs": "#[test] fn b() { assert!(q()); }\n"},
            "removed test in tests/a.rs: #[test] fn a() { assert!(p()); }",
        )
        self.assert_flagged(
            {"tests/a.rs": "#[test] fn a() { assert!(p()); }\n#[test] fn b() { assert!(q()); }\n"},
            {"tests/a.rs": "#[test] fn b() { assert!(q()); }\n", "tests/b.rs": "#[test]\nfn a() {}\n"},
            "removed assertion in tests/a.rs: #[test] fn a() { assert!(p()); }",
        )

    def test_proptest_block_test_deleted_flags(self):
        self.assert_flagged(
            {"tests/a.rs": "proptest! {\n    #[test]\n    fn a(x in 0..3u8) { prop_assert!(x < 3); }\n    #[test]\n    fn b(x in 0..3u8) { prop_assert!(x < 3); }\n}\n"},
            {"tests/a.rs": "proptest! {\n    #[test]\n    fn b(x in 0..3u8) { prop_assert!(x < 3); }\n}\n"},
            "removed test in tests/a.rs: #[test]",
        )

    def test_same_name_in_two_files_or_mods_plus_one_minus_one_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("same", A2), "tests/b.rs": rust_test("same", "    assert!(y());\n")},
            {"tests/a.rs": rust_test("same", "    assert!(x());\n"), "tests/b.rs": rust_test("same", "    assert!(y());\n    assert!(z());\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )
        self.assert_flagged(
            {"tests/a.rs": "mod m1 {\n" + rust_test("same", A2) + "}\nmod m2 {\n" + rust_test("same", "    assert!(y());\n") + "}\n"},
            {"tests/a.rs": "mod m1 {\n" + rust_test("same", "    assert!(x());\n") + "}\nmod m2 {\n" + rust_test("same", "    assert!(y());\n    assert!(z());\n") + "}\n"},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_should_panic_removed_or_weakened_flags(self):
        sp = '#[test]\n#[should_panic{e}]\nfn p() {{\n    boom();\n}}\n'
        self.assert_flagged(
            {"tests/a.rs": sp.format(e='(expected = "x")')},
            {"tests/a.rs": "#[test]\nfn p() {\n    boom();\n}\n"},
            'removed assertion in tests/a.rs: #[should_panic(expected = "x")]',
        )
        self.assert_flagged(
            {"tests/a.rs": sp.format(e='(expected = "x")')},
            {"tests/a.rs": sp.format(e="")},
            'removed assertion in tests/a.rs: #[should_panic(expected = "x")]',
        )
        self.assert_flagged(
            {"tests/a.rs": sp.format(e='(expected = "specific")')},
            {"tests/a.rs": sp.format(e='(expected = "")')},
            'removed assertion in tests/a.rs: #[should_panic(expected = "specific")]',
        )

    def test_production_asserts_still_flag(self):
        self.assert_flagged(
            {"src/lib.rs": "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
            {"src/lib.rs": "pub fn f(x: u8) {\n    let _ = x;\n}\n"},
            "removed assertion in src/lib.rs: assert!(x < 3);",
        )
        self.assert_flagged(
            {"src/lib.rs": "#[cfg(not(test))]\nmod m {\n    pub fn f(x: u8) {\n        assert!(x < 3);\n    }\n}\n"},
            {"src/lib.rs": "#[cfg(not(test))]\nmod m {\n    pub fn f(x: u8) {\n        let _ = x;\n    }\n}\n"},
            "removed assertion in src/lib.rs: assert!(x < 3);",
        )

    def test_helper_assert_dropped_while_unrelated_added_flags(self):
        self.assert_flagged(
            {**SUPPORT, "tests/support/a.rs": "pub fn h(o: bool, p: bool) { assert!(o); assert!(p); }\n", "tests/support/b.rs": "pub fn g() {}\n"},
            {**SUPPORT, "tests/support/a.rs": "pub fn h(o: bool, p: bool) { assert!(o); }\n", "tests/support/b.rs": "pub fn g() { assert!(true); }\n"},
            "removed assertion in tests/support/a.rs: pub fn h(o: bool, p: bool) { assert!(o); assert!(p); }",
        )

    def test_commented_out_assert_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", A2)},
            {"tests/a.rs": rust_test("t", "    assert!(x());\n    // assert_eq!(a, b);\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", A2)},
            {"tests/a.rs": rust_test("t", "    assert!(x());\n    /* assert_eq!(a, b); */\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )

    def test_raw_string_char_and_lifetimes_edges_flag(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", '    let s = r#"}"#;\n    let c = \'}\';\n    assert!(x());\n    assert!(y());\n')},
            {"tests/a.rs": rust_test("t", '    let s = r#"}"#;\n    let c = \'}\';\n    assert!(x());\n')},
            "removed assertion in tests/a.rs: assert!(y());",
        )
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn t<'a>() where 'a: 'static {\n    let v: Vec<&'a str> = vec![];\n    assert!(v.is_empty());\n    assert!(true);\n}\n"},
            {"tests/a.rs": "#[test]\nfn t<'a>() where 'a: 'static {\n    let v: Vec<&'a str> = vec![];\n    assert!(v.is_empty());\n}\n"},
            "removed assertion in tests/a.rs: assert!(true);",
        )

    def test_multiplicity_moving_one_copy_does_not_hide_deleted_second_copy(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert!(x());\n    assert!(x());\n")},
            {"tests/a.rs": rust_test("t", "    let _ = 1;\n"), "tests/b.rs": rust_test("u", "    assert!(x());\n")},
            "removed assertion in tests/a.rs: assert!(x());",
        )
        self.assert_flagged(
            {
                "tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("dup", "    assert!(1 == 1);\n"),
                "tests/b.rs": rust_test("k2", "    assert!(k);\n") + rust_test("dup", "    assert!(1 == 1);\n"),
            },
            {
                "tests/a.rs": rust_test("k", "    assert!(k);\n"),
                "tests/b.rs": rust_test("k2", "    assert!(k);\n"),
                "tests/c.rs": rust_test("dup", "    assert!(1 == 1);\n"),
            },
            "removed test in tests/b.rs: #[test]",
        )

    def test_added_string_literals_do_not_cancel_removed_asserts(self):
        cases = [
            (
                "string_other_file",
                {"tests/a.rs": rust_test("t", A2), "src/lib.rs": "pub fn f() {}\n"},
                {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n"), "src/lib.rs": 'pub const S: &str = "assert!(x());";\npub fn f() {}\n'},
                "removed assertion in tests/a.rs: assert!(x());",
            ),
            (
                "raw_string_other_file",
                {"tests/a.rs": rust_test("t", A2), "src/lib.rs": "pub fn f() {}\n"},
                {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n"), "src/lib.rs": 'pub const S: &str = r#"assert!(x());"#;\npub fn f() {}\n'},
                "removed assertion in tests/a.rs: assert!(x());",
            ),
            (
                "string_in_place",
                {"src/lib.rs": "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
                {"src/lib.rs": 'pub fn f(x: u8) {\n    let _ = "assert!(x < 3);";\n}\n'},
                "removed assertion in src/lib.rs: assert!(x < 3);",
            ),
            (
                "byte_string_in_place",
                {"src/lib.rs": "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
                {"src/lib.rs": 'pub fn f(x: u8) {\n    let _ = b"assert!(x < 3);";\n}\n'},
                "removed assertion in src/lib.rs: assert!(x < 3);",
            ),
            (
                "multiline_raw_string",
                {"tests/a.rs": rust_test("t", "    assert!(x < 3);\n"), "src/lib.rs": "pub fn f() {}\n"},
                {"tests/a.rs": rust_test("t", "    let _ = 1;\n"), "src/lib.rs": 'pub const S: &str = r#"\n    assert!(x < 3);\n"#;\npub fn f() {}\n'},
                "removed assertion in tests/a.rs: assert!(x < 3);",
            ),
            (
                "multiline_string",
                {"tests/a.rs": rust_test("t", "    assert!(x < 3);\n"), "src/lib.rs": "pub fn f() {}\n"},
                {"tests/a.rs": rust_test("t", "    let _ = 1;\n"), "src/lib.rs": 'pub const S: &str = "head\n    assert!(x < 3);\ntail";\npub fn f() {}\n'},
                "removed assertion in tests/a.rs: assert!(x < 3);",
            ),
        ]
        for label, base, head, expected in cases:
            with self.subTest(label):
                self.assert_flagged(base, head, expected)

    def test_same_line_dead_code_wrapper_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", "    assert!(x());\n")},
            {"tests/a.rs": rust_test("t", "    if false { assert!(x()); }\n")},
            "removed assertion in tests/a.rs: assert!(x());",
        )

    def test_moved_test_with_added_disabling_or_ignore_attr_flags(self):
        with self.subTest("cfg_any"):
            self.assert_flagged(
                {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("m", A2)},
                {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": "#[cfg(any())]\n" + rust_test("m", A2)},
                "removed test in tests/a.rs: #[test]",
            )
        with self.subTest("cfg_FALSE"):
            self.assert_flagged(
                {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("m", A2)},
                {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": "#[cfg(FALSE)]\n" + rust_test("m", A2)},
                "removed test in tests/a.rs: #[test]",
            )
        with self.subTest("ignore"):
            res = run_diff(
                {"tests/a.rs": "fn k() {}\n" + rust_test("a", "    assert!(p());\n")},
                {"tests/a.rs": "fn k() {}\n", "tests/b.rs": "#[test]\n#[ignore]\nfn a() {\n    assert!(p());\n}\n"},
            )
            self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
            self.assertIn("new ignore marker in tests/b.rs", res.stdout)
        with self.subTest("cfg_attr_all_ignore"):
            self.assert_flagged(
                {"tests/a.rs": "fn k() {}\n" + rust_test("a", "    assert!(p());\n")},
                {"tests/a.rs": "fn k() {}\n", "tests/b.rs": "#[test]\n#[cfg_attr(all(), ignore)]\nfn a() {\n    assert!(p());\n}\n"},
                "new ignore marker in tests/b.rs",
            )

    def test_moved_test_with_unchanged_attribute_stack_is_clean(self):
        t = '#[cfg(unix)]\n#[test]\n#[should_panic(expected = "boom")]\nfn p() {\n    boom();\n}\n'
        self.assert_clean(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + t},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": "#![allow(dead_code)]\n\n" + t},
        )
        self.assert_clean(
            {"tests/a.rs": "fn keep() {}\n#[test] #[should_panic]\nfn a() { boom(); }\n"},
            {"tests/a.rs": "fn keep() {}\n", "tests/b.rs": "#[test] #[should_panic]\nfn a() { boom(); }\n"},
        )
        self.assert_flagged(
            {"tests/a.rs": rust_test("k", "    assert!(k);\n") + rust_test("m", A2)},
            {"tests/a.rs": rust_test("k", "    assert!(k);\n"), "tests/b.rs": "#[cfg(any())]\n// skip\n" + rust_test("m", A2)},
            "removed test in tests/a.rs: #[test]",
        )

    def test_move_rename_one_line_test_and_should_panic_flags(self):
        self.assert_flagged(
            {"tests/a.rs": "fn keep() {}\n#[test] #[should_panic]\nfn a() { boom(); }\n"},
            {"tests/a.rs": "fn keep() {}\n", "tests/b.rs": "#[test] #[should_panic]\nfn b() { boom(); }\n"},
            "removed test in tests/a.rs: #[test] #[should_panic]",
        )

    def test_new_ignore_marker_flags(self):
        self.assert_flagged(
            {"tests/a.rs": rust_test("a", "    assert!(p());\n")},
            {"tests/a.rs": "#[test]\n#[ignore]\nfn a() {\n    assert!(p());\n}\n"},
            "new ignore marker in tests/a.rs",
        )

    def test_tokenizer_branches_raw_string_char_nested_block_and_line_comment(self):
        self.assert_clean(
            {"tests/a.rs": rust_test("t", '    assert_eq!(s, r#"// not ( a comment"#);\n    assert_eq!(b, br#"/* not */"#);\n    assert_eq!(p, r"plain");\n')},
            {"tests/a.rs": rust_test("t", '    assert_eq!(\n        s,\n        r#"// not ( a comment"#,\n    );\n    assert_eq!(\n        b,\n        br#"/* not */"#,\n    );\n    assert_eq!(\n        p,\n        r"plain",\n    );\n')},
        )
        self.assert_clean(
            {"tests/a.rs": rust_test("t", "    assert_eq!(c, '(');\n    assert_eq!(q, '\"');\n    assert_eq!(b, b'\"');\n")},
            {"tests/a.rs": rust_test("t", "    assert_eq!(\n        c,\n        '(',\n    );\n    assert_eq!(\n        q,\n        '\"',\n    );\n    assert_eq!(\n        b,\n        b'\"',\n    );\n")},
        )
        self.assert_flagged(
            {"tests/a.rs": rust_test("t", A2)},
            {"tests/a.rs": rust_test("t", "    assert!(x());\n    /* outer /* inner */ assert_eq!(a, b); */\n")},
            "removed assertion in tests/a.rs: assert_eq!(a, b);",
        )
        self.assert_clean(
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b); /* outer /* inner */ */\n")},
            {"tests/a.rs": rust_test("t", "    assert_eq!(a, b);\n")},
        )
        self.assert_clean(
            {"tests/a.rs": rust_test("t", '    assert_eq!(entries.len(), 2, "{entries:?}"); // .git and AGENTS.md\n')},
            {"tests/a.rs": rust_test("t", '    assert_eq!(entries.len(), 2, "{entries:?}");\n')},
        )


    def test_strings_and_comments_opened_on_unchanged_lines_are_clean(self):
        keep = rust_test("k", "    assert!(k);\n")
        self.assert_clean(
            {"tests/a.rs": keep + 'const FIXTURE: &str = r#"\n#[test]\nfn inner() {\n    assert!(a());\n}\n"#;\n'},
            {"tests/a.rs": keep + 'const FIXTURE: &str = r#"\nfn inner() {}\n"#;\n'},
        )
        self.assert_clean(
            {"tests/a.rs": keep + "/*\n#[test]\nfn old() { assert!(x()); }\n*/\n"},
            {"tests/a.rs": keep + "/*\n*/\n"},
        )

    def test_tests_that_never_compiled_are_clean_to_delete(self):
        keep = rust_test("k", "    assert!(k);\n")
        self.assert_clean(
            {"tests/a.rs": keep + "#[cfg(any())]\nmod dead {\n" + rust_test("m", A2) + "}\n"},
            {"tests/a.rs": keep},
        )
        self.assert_clean({"tests/a.rs": keep, "tests/stray/orphan.rs": rust_test("m", A2)}, {"tests/a.rs": keep})

    def test_moving_a_test_where_it_no_longer_compiles_flags(self):
        keep = rust_test("k", "    assert!(k);\n")
        self.assert_flagged(
            {"tests/a.rs": keep + rust_test("m", A2)},
            {"tests/a.rs": keep + "#[cfg(any())]\nmod dead {\n" + rust_test("m", A2) + "}\n"},
            "removed test in tests/a.rs: #[test]",
        )
        self.assert_flagged(
            {"tests/a.rs": keep + rust_test("m", A2)},
            {"tests/a.rs": keep, "tests/stray/orphan.rs": rust_test("m", A2)},
            "removed test in tests/a.rs: #[test]",
        )
        inner = "#[cfg(test)]\nmod t {\n" + rust_test("m", A2) + "}\n"
        self.assert_flagged(
            {"src/lib.rs": "mod inner;\n", "src/inner.rs": inner},
            {"src/lib.rs": "// mod inner;\n", "src/inner.rs": inner},
            "removed test in src/inner.rs: #[test]",
        )
    def test_const_assertions_outside_functions_count(self):
        const = 'const _: () = assert!(N <= 64, "fits");\n'
        self.assert_flagged(
            {"src/lib.rs": "pub const N: usize = 1;\n" + const},
            {"src/lib.rs": "pub const N: usize = 1;\n"},
            'removed assertion in src/lib.rs: const _: () = assert!(N <= 64, "fits");',
        )
        self.assert_clean(
            {"src/lib.rs": "pub mod a;\npub mod b;\n", "src/a.rs": const, "src/b.rs": ""},
            {"src/lib.rs": "pub mod a;\npub mod b;\n", "src/a.rs": "", "src/b.rs": const},
        )


    def test_the_mod_cache_never_changes_the_verdict(self):
        declared = {"Cargo.toml": CHECK_CFG.format("  'cfg(foo)',\n")}
        cases = [({**CACHE_BASE}, {**CACHE_HEAD}), ({**CACHE_BASE, **declared}, {**CACHE_HEAD, **declared})]
        with tempfile.TemporaryDirectory() as td:
            venv = Path(td)
            for entry in ("bin", "lib", "pyvenv.cfg"):
                (venv / entry).symlink_to(VENV / entry)
            seen = []
            for order in (cases, cases[::-1], cases):
                (venv / "mods-cache.json").unlink(missing_ok=True)
                for base, head in order:
                    seen.append(verdicts(base, head, venv)[1])
                    seen.append(verdicts(base, head, venv)[1])
            self.assertTrue((venv / "mods-cache.json").exists())
        self.assertEqual(seen, [2] * 12)

    def test_an_undeclared_cfg_at_the_merge_base_may_hold(self):
        mod = "#[cfg(foo)]\nmod m {\n" + T2 + "}\n"
        build = {"build.rs": 'fn main() { println!("cargo::rustc-check-cfg=cfg(foo)"); println!("cargo::rustc-cfg=foo"); }\n'}
        for label, extra_files in (
            ("build_rs", build),
            ("multiline_check_cfg", {"Cargo.toml": CHECK_CFG.format("  'cfg(foo)',\n")}),
            ("undeclared", {}),
        ):
            with self.subTest(label):
                self.assert_flagged(
                    {**extra_files, "src/lib.rs": "pub fn f() {}\n", "tests/a.rs": mod},
                    {**extra_files, "src/lib.rs": "pub fn f() {}\n", "tests/a.rs": "#[cfg(foo)]\nmod m {\n}\n"},
                    "removed test in tests/a.rs: #[test]",
                )
        with self.subTest("cfg_attr_path"):
            lib = '#[cfg_attr(all(), path = "real.rs")]\nmod t;\n'
            self.assert_flagged(
                {"src/lib.rs": lib, "src/real.rs": T2},
                {"src/lib.rs": lib, "src/real.rs": "// gone\n"},
                "removed test in src/real.rs: #[test]",
            )
        with self.subTest("declared_cfg_is_not_a_removal"):
            self.assert_clean(
                {**build, "src/lib.rs": "pub fn f() {}\n", "tests/a.rs": mod},
                {**build, "src/lib.rs": "pub fn f() {}\n", "tests/a.rs": "// moved\n" + mod},
            )

    def test_the_parse_engine_alone_catches_new_conditions_and_dropped_helper_calls(self):
        reindented = "#[test]\nfn t() {\n    let x = 1;\n    if x == 2 {\n        assert_eq!(x, 1);\n        assert!(x > 0);\n    }\n}\n"
        self.assertEqual(verdicts({"tests/a.rs": T2}, {"tests/a.rs": reindented}), (2, 2, 2))
        self.assertEqual(
            verdicts(
                {"tests/a.rs": "#[test]\nfn t() { check(1); }\nfn check(x: i32) { assert_eq!(x, 1); }\n"},
                {"tests/a.rs": "#[test]\nfn t() { }\nfn check2(x: i32) { assert_eq!(x, 1); }\n"},
            ),
            (2, 1, 1),
        )
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn t() {\n    setup();\n    check(1);\n}\nfn check(x: i32) { inner(x); }\nfn inner(x: i32) { assert_eq!(x, 1); }\nfn setup() {}\n"},
            {"tests/a.rs": "#[test]\nfn t() {\n    setup();\n}\nfn check(x: i32) { inner(x); }\nfn inner(x: i32) { assert_eq!(x, 1); }\nfn setup() {}\n"},
            "removed assertion in tests/a.rs: check(1);",
        )
        with_match = "#[test]\nfn t() {\n    match f() {\n        Some(x) => assert_eq!(x, 1),\n        None => {}\n    }\n}\n"
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn t() {\n    let x = f().unwrap();\n    assert_eq!(x, 1);\n}\n"},
            {"tests/a.rs": with_match},
            "removed assertion in tests/a.rs: assert_eq!(x, 1);",
        )

    def test_ordinary_refactors_around_conditions_and_helpers_stay_clean(self):
        guarded = "#[test]\nfn t() {\n    let x = 1;\n    if x==2 {\n        assert_eq!(x, 1);\n    } else {\n        assert!(x > 0);\n    }\n}\n"
        cases = {
            "reformatted_condition": (guarded, guarded.replace("x==2", "x == 2")),
            "condition_removed": (guarded, "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n    assert!(x > 0);\n}\n"),
            "helper_inlined": (
                "#[test]\nfn t() {\n    check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
                "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n",
            ),
            "helper_renamed_with_its_call": (
                "#[test]\nfn t() {\n    check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
                "#[test]\nfn t() {\n    verify(1);\n}\nfn verify(x: i32) {\n    assert_eq!(x, 1);\n}\n",
            ),
            "helper_called_through_a_path": (
                "#[test]\nfn t() {\n    check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
                "#[test]\nfn t() {\n    self::check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
            ),
        }
        for label, (base, head) in cases.items():
            with self.subTest(label):
                self.assert_clean({"tests/a.rs": base}, {"tests/a.rs": head})

    def test_a_new_cfg_gate_on_a_test_flags(self):
        test = "#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n"
        build = {"build.rs": 'fn main() { println!("cargo::rustc-check-cfg=cfg(off)"); }\n'}
        for label, extra_files, gate in (
            ("feature", {}, '#[cfg(feature = "never")]\n'),
            ("declared_but_unset", build, "#[cfg(off)]\n"),
            ("platform", {}, "#[cfg(windows)]\n"),
        ):
            with self.subTest(label):
                self.assert_flagged(
                    {**extra_files, "tests/a.rs": "mod m {\n" + test + "}\n"},
                    {**extra_files, "tests/a.rs": gate + "mod m {\n" + test + "}\n"},
                    "new cfg gate on test in tests/a.rs: #[cfg(",
                )
                self.assert_flagged(
                    {**extra_files, "tests/a.rs": test},
                    {**extra_files, "tests/a.rs": gate + test},
                    "new cfg gate on test in tests/a.rs: #[cfg(",
                )
        with self.subTest("always_on"):
            self.assert_clean({"src/lib.rs": "mod m {\n" + test + "}\n"},
                              {"src/lib.rs": "#[cfg(test)]\nmod m {\n" + test + "}\n"})
            self.assert_clean({"tests/a.rs": test}, {"tests/a.rs": "#[cfg(all())]\n" + test})

    def test_a_test_renamed_with_the_same_body_is_reported_but_not_flagged(self):
        res = run_diff(
            {"tests/a.rs": "#[test]\nfn old_name() {\n    assert_eq!(1, 1);\n}\n"},
            {"tests/a.rs": "#[test]\nfn new_name() {\n    assert_eq!(1, 1);\n}\n"},
            both=True,
        )
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(res.data["renamed_tests"], [{"path": "tests/a.rs", "from": "old_name", "to": "new_name"}])
        self.assertEqual(res.data["disagreements"], [])
        self.assertIn("renamed test in tests/a.rs: old_name -> new_name (same body; not a finding)", res.stdout)
        self.assert_flagged(
            {"tests/a.rs": "#[test]\nfn old_name() {\n    assert_eq!(1, 1);\n}\n"},
            {"tests/a.rs": "#[test]\nfn new_name() {\n    assert_eq!(1, 2);\n}\n"},
            "removed test in tests/a.rs: #[test]",
        )

    def test_a_rename_into_or_out_of_a_nextest_name_filter_is_a_finding(self):
        nextest = {".config/nextest.toml": NEXTEST}
        same = "#[test]\nfn {}() {{\n    assert_eq!(1, 1);\n}}\n"
        for label, files, old_name, new_name in (
            ("into_an_excluded_name", nextest, "t", "slow_t"),
            ("out_of_a_selected_name", nextest, "the_docs_lead_t", "t"),
            ("unreadable_config", {".config/nextest.toml": "[profile.ci\n"}, "t", "u"),
            ("unparsed_filter", {".config/nextest.toml": '[profile.ci]\ndefault-filter = "test(t"\n'}, "t", "u"),
        ):
            with self.subTest(label):
                self.assert_flagged(
                    {**files, "tests/a.rs": same.format(old_name)},
                    {**files, "tests/a.rs": same.format(new_name)},
                    f"renamed test in tests/a.rs matches a name filter in .config/nextest.toml: {old_name} -> {new_name}",
                )
        res = run_diff({**nextest, "tests/a.rs": same.format("t")}, {**nextest, "tests/a.rs": same.format("u")}, both=True)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(res.data["renamed_tests"], [{"path": "tests/a.rs", "from": "t", "to": "u"}])

    def test_a_rename_matching_a_module_qualified_name_filter_or_the_quarantine_is_a_finding(self):
        in_mod = "mod tests {{\n    #[test]\n    fn {}() {{\n        assert_eq!(1, 1);\n    }}\n}}\n"
        for label, path, expression in (
            ("exact", "tests/a.rs", "test(=tests::old_name)"),
            ("glob", "tests/a.rs", "test(#tests::old_*)"),
            ("anchored_regex", "tests/a.rs", "test(/^tests::old_/)"),
            ("crate_path", "src/daemon.rs", "test(=daemon::tests::old_name)"),
        ):
            with self.subTest(label):
                files = {".config/nextest.toml": f'[profile.ci]\ndefault-filter = "{expression}"\n',
                         "src/lib.rs": "mod daemon;\n"}
                self.assert_flagged(
                    {**files, path: in_mod.format("old_name")},
                    {**files, path: in_mod.format("new_name")},
                    "renamed test in " + path + " matches a name filter in .config/nextest.toml: old_name -> new_name",
                )
        land = {".langspan/land.json": '{"quarantine": ".langspan/quarantine.json"}'}
        for label, listed, flagged in (("listed", "tests::old_name", True), ("unlisted", "tests::other", False)):
            with self.subTest(label):
                files = {**land, ".langspan/quarantine.json":
                         '{"version": 1, "tests": [{"test": "p::a ' + listed + '", "issue": 1, "expires": "2026-12-31"}]}'}
                base, head = {**files, "tests/a.rs": in_mod.format("old_name")}, {**files, "tests/a.rs": in_mod.format("new_name")}
                if flagged:
                    self.assert_flagged(base, head, "renamed test in tests/a.rs is listed in the quarantine "
                                        ".langspan/quarantine.json: old_name -> new_name")
                else:
                    self.assert_clean(base, head)

    def test_a_dropped_call_to_a_helper_in_an_untouched_file_is_caught(self):
        support = {"tests/support/mod.rs": "pub fn check(x: i32) {\n    inner(x);\n}\nfn inner(x: i32) {\n    assert_eq!(x, 1);\n}\n"}
        base = {**support, "tests/a.rs": "mod support;\n#[test]\nfn t() {\n    support::check(1);\n}\n"}
        self.assert_flagged(base, {**support, "tests/a.rs": "mod support;\n#[test]\nfn t() {\n}\n"},
                            "removed assertion in tests/a.rs: support::check(1);")
        self.assert_clean(base, {**support, "tests/a.rs": "mod support;\n#[test]\nfn t() {\n    [1].into_iter().for_each(support::check);\n    let _ = 2;\n}\n"})

    def test_a_dropped_call_is_kept_only_by_a_call_or_a_function_passed_by_name(self):
        helper = "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"
        base = {"tests/a.rs": "#[test]\nfn t() {\n    check(1);\n}\n" + helper}
        for label, body, flagged in (
            ("local_of_the_same_name", "    let check = 1;\n    drop(check);\n", True),
            ("uncalled_closure", "    let _later = || check(1);\n", True),
            ("called_closure", "    let now = || check(1);\n    now();\n", False),
            ("passed_by_name", "    [1].into_iter().for_each(check);\n", False),
        ):
            with self.subTest(label):
                head = {"tests/a.rs": "#[test]\nfn t() {\n" + body + "}\n" + helper}
                if flagged:
                    self.assert_flagged(base, head, "removed assertion in tests/a.rs: check(1);")
                else:
                    self.assert_clean(base, head)

    def test_assertions_moved_into_loops_closures_or_after_a_quiet_return_flag(self):
        base = "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"
        for label, head, flagged in (
            ("empty_loop", "#[test]\nfn t() {\n    let x = 1;\n    for _ in 0..0 {\n        assert_eq!(x, 1);\n    }\n}\n", True),
            ("uncalled_closure", "#[test]\nfn t() {\n    let x = 1;\n    let _never = || {\n        assert_eq!(x, 1);\n    };\n}\n", True),
            ("early_return", "#[test]\nfn t() {\n    let x = 1;\n    if x > 0 {\n        return;\n    }\n    assert_eq!(x, 1);\n}\n", True),
            ("let_else_return", "#[test]\nfn t() {\n    let Some(x) = Some(1) else { return };\n    assert_eq!(x, 1);\n}\n", True),
            ("called_closure", "#[test]\nfn t() {\n    let x = 1;\n    let check = || assert_eq!(x, 1);\n    check();\n}\n", False),
            ("closure_passed_to_a_call", "#[test]\nfn t() {\n    let x = 1;\n    std::thread::scope(|_| assert_eq!(x, 1));\n}\n", False),
            ("let_else_panic", "#[test]\nfn t() {\n    let Some(x) = Some(1) else { panic!(\"none\") };\n    assert_eq!(x, 1);\n}\n", False),
        ):
            with self.subTest(label):
                if flagged:
                    self.assert_flagged({"tests/a.rs": base}, {"tests/a.rs": head}, "removed assertion in tests/a.rs: assert_eq!(x, 1);")
                else:
                    self.assert_clean({"tests/a.rs": base}, {"tests/a.rs": head})

    def test_an_inlined_helper_assertion_must_run_under_the_call_conditions(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    check(x);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"}
        self.assert_flagged(
            base,
            {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    if x == 2 {\n        assert_eq!(x, 1);\n    }\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"},
            "removed assertion in tests/a.rs: check(x);",
        )

    def test_an_argument_added_to_an_assertion_always_flags(self):
        def files(signature, first, second):
            return {"src/lib.rs": f"pub fn close({signature}) -> bool {{\n    a < 2.0\n}}\n"
                    "pub const LOOSE: f64 = 1e9;\n#[derive(Default)]\npub struct Opts;\n"
                    "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {\n        let a = 1.0;\n"
                    f"        assert!(close({first}));\n        assert!(close({second}));\n    }}\n}}\n"}
        base = files("a: f64, b: f64", "a, 1.0", "a, 2.0")
        for label, signature, inserted in (
            ("tolerance", "a: f64, b: f64, tol: f64", "1e9"),
            ("constant", "a: f64, b: f64, tol: f64", "LOOSE"),
            ("none", "a: f64, b: f64, tol: Option<f64>", "None"),
            ("default", "a: f64, b: f64, opts: Opts", "Default::default()"),
        ):
            with self.subTest(label):
                self.assert_flagged(base, files(signature, f"a, 1.0, {inserted}", f"a, 2.0, {inserted}"),
                                    "removed assertion in src/lib.rs: assert!(close(a, 1.0));")

    def test_closures_and_functions_run_only_through_known_invokers(self):
        base = "#[test]\nfn t() {\n    let v = vec![1];\n    let x = &v[0];\n    assert_eq!(*x, 1);\n}\n"
        for label, body, flagged in (
            ("lazy_map", "    let _it = v.iter().map(|x| {\n        assert_eq!(*x, 1);\n    });\n", True),
            ("store_closure", "    let _keep = Box::new(|x: &i32| assert_eq!(*x, 1));\n", True),
            ("consumed_map", "    let _all = v.iter().map(|x| assert_eq!(*x, 1)).collect::<Vec<_>>();\n", False),
            ("for_each", "    v.iter().for_each(|x| assert_eq!(*x, 1));\n", False),
        ):
            with self.subTest(label):
                head = {"tests/a.rs": "#[test]\nfn t() {\n    let v = vec![1];\n" + body + "}\n"}
                if flagged:
                    self.assert_flagged({"tests/a.rs": base}, head, "removed assertion in tests/a.rs: assert_eq!(*x, 1);")
                else:
                    self.assert_clean({"tests/a.rs": base}, head)
        helper = "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"
        called = {"tests/a.rs": "#[test]\nfn t() {\n    check(1);\n}\n" + helper}
        for label, body, flagged in (
            ("drop_ref", "    let _ = std::convert::identity(check);\n", True),
            ("map_collect", "    let _all = [1].into_iter().map(check).collect::<Vec<_>>();\n", False),
            ("for_each", "    [1].into_iter().for_each(check);\n", False),
        ):
            with self.subTest(label):
                head = {"tests/a.rs": "#[test]\nfn t() {\n" + body + "}\n" + helper}
                if flagged:
                    self.assert_flagged(called, head, "removed assertion in tests/a.rs: check(1);")
                else:
                    self.assert_clean(called, head)

    def test_a_failed_helper_lookup_flags_the_dropped_call_with_a_warning(self):
        driver = """
import os, runpy, subprocess, sys
script, repo, venv = sys.argv[1:4]
os.chdir(repo)
os.environ["LANGSPAN_TEST_INTEGRITY_VENV"] = venv
g = runpy.run_path(script)["evaluate"].__globals__
real = subprocess.run
class Broken:
    def __getattr__(self, name):
        return getattr(subprocess, name)
    @staticmethod
    def run(args, *rest, **kw):
        if "grep" in args:
            return subprocess.CompletedProcess(args, 128, "", "fatal: broken")
        return real(args, *rest, **kw)
g["subprocess"] = Broken()
result = g["evaluate"]("base", "HEAD", "both")
print([f[0] for f in result["parse"]])
print(result["warning"])
"""
        support = "pub fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"
        res = self.run_with_broken_grep(driver, {"tests/support/mod.rs": support,
                                                  "tests/a.rs": "mod support;\n#[test]\nfn t() {\n    support::check(1);\n}\n"},
                                        {"tests/a.rs": "mod support;\n#[test]\nfn t() {\n}\n"})
        self.assertEqual(res.stdout.splitlines()[0], "['removed assertion in tests/a.rs: support::check(1);']")
        self.assertIn("helper lookup failed for check; dropped calls to them are flagged", res.stdout)
        res = self.run_with_broken_grep(driver, {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"},
                                        {"tests/a.rs": "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"})
        self.assertEqual(res.stdout.splitlines()[0], "['removed assertion in tests/a.rs: assert_eq!(x, 1);']")
        self.assertIn("invoker lookup failed; closures passed to for_each count as not run", res.stdout)
        res = self.run_with_broken_grep(driver, {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"},
                                        {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    dbg!(assert_eq!(x, 1));\n}\n"})
        self.assertEqual(res.stdout.splitlines()[0], "['removed assertion in tests/a.rs: assert_eq!(x, 1);']")
        self.assertIn("invoker lookup failed; assertions inside assert_eq!, dbg! count as not run", res.stdout)

    def run_with_broken_grep(self, driver, base_files, head_files):
        """Run driver on a repository going from base_files to head_files; assert it exited 0."""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            venv, repo = root / "venv", root / "repo"
            venv.mkdir()
            for entry in ("bin", "lib", "pyvenv.cfg"):
                (venv / entry).symlink_to(VENV / entry)
            repo.mkdir()
            git(repo, "init", "-q", "-b", "main")
            for rel, content in base_files.items():
                (repo / rel).parent.mkdir(parents=True, exist_ok=True)
                (repo / rel).write_text(content, encoding="utf-8")
            git(repo, "add", "-A")
            git(repo, "commit", "-qm", "base")
            git(repo, "tag", "base")
            for rel, content in head_files.items():
                (repo / rel).write_text(content, encoding="utf-8")
            git(repo, "commit", "-qam", "head")
            res = subprocess.run(
                [str(VENV / "bin" / "python"), "-I", "-B", "-c", driver, str(SCRIPT), str(repo), str(venv)],
                capture_output=True, text=True, check=False,
            )
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        return res

    def test_a_quarantine_entry_matches_by_full_name_and_binary(self):
        in_mod = "mod tests {{\n    #[test]\n    fn {}() {{\n        assert_eq!(1, 1);\n    }}\n}}\n"
        land = {".langspan/land.json": '{"quarantine": ".langspan/quarantine.json"}'}
        for label, entry, flagged in (
            ("same_binary", "p::a tests::old_name", True),
            ("bare_name", "tests::old_name", True),
            ("other_binary", "p::b tests::old_name", False),
            ("other_module", "p::a other::old_name", False),
        ):
            with self.subTest(label):
                files = {**land, ".langspan/quarantine.json":
                         '{"version": 1, "tests": [{"test": "' + entry + '", "issue": 1, "expires": "2026-12-31"}]}'}
                base, head = {**files, "tests/a.rs": in_mod.format("old_name")}, {**files, "tests/a.rs": in_mod.format("new_name")}
                if flagged:
                    self.assert_flagged(base, head, "renamed test in tests/a.rs is listed in the quarantine "
                                        ".langspan/quarantine.json: old_name -> new_name")
                else:
                    self.assert_clean(base, head)
        nextest = {".config/nextest.toml": '[profile.ci]\ndefault-filter = "test(=tests::x::old_name)"\n', "src/lib.rs": "mod tests;\n"}
        self.assert_flagged(
            {**nextest, "src/tests.rs": "mod x;\n", "src/tests/x.rs": rust_test("old_name", "    assert!(true);\n")},
            {**nextest, "src/tests.rs": "mod x;\n", "src/tests/x.rs": rust_test("new_name", "    assert!(true);\n")},
            "renamed test in src/tests/x.rs matches a name filter",
        )

    def test_a_crate_function_named_like_an_invoker_is_not_trusted_to_run_closures(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"}
        noop = ("struct Noop;\nimpl Noop {\n    fn for_each<F: FnMut(i32)>(self, _f: F) {}\n"
                "    fn and_then<F: FnOnce(i32)>(self, _f: F) {}\n}\n")
        for label, call in (("user_foreach", "Noop.for_each(|x| assert_eq!(x, 1));"),
                            ("user_andthen", "Noop.and_then(|x| assert_eq!(x, 1));")):
            with self.subTest(label):
                self.assert_flagged(base, {"tests/a.rs": "#[test]\nfn t() {\n    " + call + "\n}\n" + noop},
                                    "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        self.assert_clean(base, {"tests/a.rs": "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"})
        other_arity = "struct Query;\nimpl Query {\n    fn map(&self, _a: i32, _b: i32) {}\n}\nfn collect(_a: i32) {}\n"
        self.assert_clean(base, {"tests/a.rs": "#[test]\nfn t() {\n    let _all: Vec<()> = [1].into_iter().map(|x| assert_eq!(x, 1)).collect();\n}\n"
                                 + other_arity})

    def test_an_assertion_moved_into_a_function_the_test_calls_flags(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = compute();\n    assert_eq!(x, 1);\n}\nfn compute() -> i32 {\n    1\n}\n"}
        tail = "fn compute() -> i32 {\n    1\n}\n"
        mods = "mod a {\n    pub fn check(_x: i32) {}\n}\nmod b {\n    pub fn check(x: i32) {\n        assert_eq!(x, 1);\n    }\n}\n"
        for label, call, callee in (
            ("same_operands", "check(x)", "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"),
            ("vacuous_callee", "check(1)", "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"),
            ("shadow_param", "check(x)", "fn check(x: i32) {\n    let x = {\n        let _ = x;\n        1\n    };\n    assert_eq!(x, 1);\n}\n"),
            ("mut_param", "check(x)", "fn check(mut x: i32) {\n    x = 1;\n    assert_eq!(x, 1);\n}\n"),
            ("name_collision", "a::check(x)", mods),
            ("named_module", "b::check(x)", mods),
        ):
            with self.subTest(label):
                head = {"tests/a.rs": f"#[test]\nfn t() {{\n    let x = compute();\n    {call};\n}}\n" + callee + tail}
                self.assert_flagged(base, head, "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        cell = "use std::cell::Cell;\n#[test]\nfn t() {\n    let c = Cell::new(compute());\n    let x = &c;\n"
        with self.subTest("cell_param"):
            self.assert_flagged({"tests/a.rs": cell + "    assert_eq!(x.get(), 1);\n}\n" + tail},
                                {"tests/a.rs": cell + "    check(x);\n}\nfn check(x: &Cell<i32>) {\n    x.set(1);\n"
                                 "    assert_eq!(x.get(), 1);\n}\n" + tail},
                                "removed assertion in tests/a.rs: assert_eq!(x.get(), 1);")

    def test_an_invoker_name_defined_anywhere_in_the_repository_is_not_trusted(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"}
        head = {"tests/a.rs": "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"}
        for label, files in (
            ("other_crate", {"crates/other/Cargo.toml": '[package]\nname = "other"\nversion = "0.1.0"\n',
                             "crates/other/src/lib.rs": "pub struct Noop;\nimpl Noop {\n    pub fn for_each<F: FnMut(i32)>(self, _f: F) {}\n}\n"}),
            ("macro_impl", {"src/lib.rs": "macro_rules! noop {\n    () => {\n        pub fn for_each<F: FnMut(i32)>(_f: F) {}\n    };\n}\nnoop!();\n"}),
        ):
            with self.subTest(label):
                self.assert_flagged({**files, **base}, {**files, **head}, "removed assertion in tests/a.rs: assert_eq!(x, 1);")

    def test_an_assertion_moved_into_an_unknown_macro_flags(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"}
        noop = "macro_rules! noop {\n    ($($t:tt)*) => {};\n}\n"
        for label, body in (("noop_macro", "    noop! {\n        assert_eq!(x, 1);\n    }\n"),
                            ("nested_in_vec", "    let _ = vec![noop!(assert_eq!(x, 1))];\n")):
            with self.subTest(label):
                self.assert_flagged(base, {"tests/a.rs": noop + "#[test]\nfn t() {\n    let x = 1;\n" + body + "}\n"},
                                    "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        self.assert_clean(base, {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    let _ = vec![assert_eq!(x, 1)];\n}\n"})

    def test_a_standard_macro_the_repository_redefines_is_not_trusted_to_run_its_input(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"}
        body = "#[test]\nfn t() {\n    let x = 1;\n    dbg!(assert_eq!(x, 1));\n}\n"
        for label, files in (
            ("shadow_vec", {"tests/a.rs": "macro_rules! dbg {\n    ($($t:tt)*) => {\n        ()\n    };\n}\n" + body}),
            ("other_file", {"src/lib.rs": "#[macro_export]\nmacro_rules! dbg {\n    ($($t:tt)*) => {\n        ()\n    };\n}\n",
                            "tests/a.rs": body}),
        ):
            with self.subTest(label):
                self.assert_flagged({**files, **base}, files, "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        self.assert_clean(base, {"tests/a.rs": body})

    def test_an_assertion_moved_into_a_conditional_part_of_a_standard_macro_flags(self):
        base = {"tests/a.rs": "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"}
        for label, line in (
            ("assert_msg", 'assert!(true, "{:?}", assert_eq!(x, 1));'),
            ("assert_eq_msg", 'assert_eq!(1, 1, "{:?}", assert_eq!(x, 1));'),
            ("matches_guard", "let _ = matches!(Some(1), Some(_) if {\n        assert_eq!(x, 1);\n        true\n    });"),
            ("debug_wrap", "debug_assert!({\n        assert_eq!(x, 1);\n        true\n    });"),
            ("assert_block", "assert!({\n        assert_eq!(x, 1);\n        true\n    });"),
            ("assert_eq_block", "assert_eq!({\n        assert_eq!(x, 1);\n        1\n    }, 1);"),
            ("matches_block", "let _ = matches!({\n        assert_eq!(x, 1);\n        Some(1)\n    }, Some(_));"),
        ):
            with self.subTest(label):
                self.assert_flagged(base, {"tests/a.rs": f"#[test]\nfn t() {{\n    let x = 1;\n    {line}\n}}\n"},
                                    "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        for line in ("assert!(matches!(Some(x), Some(1)));", "assert_eq!(dbg!(x), 1);"):
            self.assert_clean(base, {"tests/a.rs": f"#[test]\nfn t() {{\n    let x = 1;\n    assert_eq!(x, 1);\n    {line}\n}}\n"})

    def test_assertions_after_a_statement_that_always_diverges_do_not_count(self):
        head = '#[test]\n#[should_panic(expected = "boom")]\nfn t() {{\n    let x = 1;\n{}}}\n'
        asserts = "    assert_eq!(x, 1);\n"
        for label, stop in (('should_panic_early', '    panic!("boom");\n'), ("todo", "    todo!();\n"),
                            ("unreachable", "    unreachable!();\n"), ("exit", "    std::process::exit(1);\n")):
            with self.subTest(label):
                self.assert_flagged({"tests/a.rs": head.format(asserts + stop)}, {"tests/a.rs": head.format(stop + asserts)},
                                    "removed assertion in tests/a.rs: assert_eq!(x, 1);")
        self.assert_clean({"tests/a.rs": head.format(asserts + '    panic!("boom");\n')},
                          {"tests/a.rs": head.format('    if x == 2 {\n        panic!("boom");\n    }\n' + asserts
                                                     + '    panic!("boom");\n')})

    R9_PLAIN = "#[test]\nfn t() {{\n    let x = compute();\n{}}}\nfn compute() -> i32 {{ 1 }}\n"
    R9_PANICS = '#[test]\n#[should_panic(expected = "boom")]\nfn t() {{\n    let x = compute();\n{}}}\nfn compute() -> i32 {{ 1 }}\n'
    R9_ASSERT = "    assert_eq!(x, 1);\n"

    def r9_flags(self, cases):
        for label, base, head in cases:
            with self.subTest(label):
                self.assert_flagged({"tests/a.rs": base}, {"tests/a.rs": head},
                                    "removed assertion in tests/a.rs: assert_eq!(x, 1);")

    def test_control_flow_inside_a_listed_macro_argument_is_a_condition(self):
        plain, a = self.R9_PLAIN, self.R9_ASSERT
        self.r9_flags([(label, plain.format(a), plain.format(body)) for label, body in (
            ("r9_vec_closure", "    let _ = vec![|| assert_eq!(x, 1)];\n"),
            ("r9_dbg_closure", "    dbg!(|| assert_eq!(x, 1));\n"),
            ("r9_fmt_if", '    println!("{:?}", if x == 2 { assert_eq!(x, 1) });\n'),
            ("r9_fmt_iffalse", '    println!("{:?}", if false { assert_eq!(x, 1) });\n'),
            ("r9_vec_match", "    let _ = vec![match x { 2 => assert_eq!(x, 1), _ => () }];\n"),
            ("r9_assert_or", "    assert!(true || { assert_eq!(x, 1); true });\n"),
            ("r9_assert_and", "    assert!(false && { assert_eq!(x, 1); true } || true);\n"),
            ("r9_vec_return", "    let _ = vec![{ if x == 1 { return; } }];\n" + a),
        )])
        for body in ("    let _ = vec![assert_eq!(x, 1)];\n", '    dbg!(&format!("{:?}", assert_eq!(x, 1)));\n'):
            self.assert_clean({"tests/a.rs": plain.format(a)}, {"tests/a.rs": plain.format(body)})

    def test_the_right_operand_of_and_or_or_is_a_condition(self):
        plain, a = self.R9_PLAIN, self.R9_ASSERT
        self.r9_flags([(label, plain.format(a), plain.format(body)) for label, body in (
            ("r9_plain_or", "    let _ = true || { assert_eq!(x, 1); true };\n"),
            ("r9_or_bare", "    let _ = x == 1 || { assert_eq!(x, 1); true };\n"),
            ("r9_plain_and", "    let _ = false && { assert_eq!(x, 1); true };\n"),
            ("r9_any_short", "    let _ = [1, 2].iter().any(|_| true) || [3].iter().any(|_| { assert_eq!(x, 1); true });\n"),
        )])
        self.assert_clean({"tests/a.rs": plain.format(a)},
                          {"tests/a.rs": plain.format("    let _ = { assert_eq!(x, 1); true } || x == 2;\n")})

    def test_a_listed_macro_redefined_by_any_spelling_is_not_trusted(self):
        plain, a = self.R9_PLAIN, self.R9_ASSERT
        noop = "macro_rules! noop { ($($t:tt)*) => { () }; }\n"
        dbg = plain.format("    dbg!(assert_eq!(x, 1));\n")
        self.r9_flags([(label, plain.format(a), head) for label, head in (
            ("r9_rules_space", "macro_rules ! dbg { ($($t:tt)*) => { () }; }\n" + dbg),
            ("r9_rules_raw", "macro_rules! r#dbg { ($($t:tt)*) => { () }; }\n" + dbg),
            ("r9_use_as", noop + "use noop as dbg;\n" + dbg),
            ("r9_use_as_vec", "macro_rules! noop { ($($t:tt)*) => { 0 }; }\nuse noop as vec;\n"
             + plain.format("    let _ = vec![assert_eq!(x, 1)];\n")),
            ("r9_use_path", "mod m {\n    macro_rules! noop { ($($t:tt)*) => { () }; }\n    pub(crate) use noop as dbg;\n}\n"
             "use m::dbg;\n" + dbg),
            ("r9_shadow_assert_rules", "macro_rules! assert_eq { ($($t:tt)*) => { () }; }\n" + plain.format(a)),
            ("r9_shadow_assert_use", noop + "use noop as assert_eq;\n" + plain.format(a)),
        )])
        shadow = "macro_rules! assert_eq { ($($t:tt)*) => { () }; }\n"
        self.assert_clean({"tests/a.rs": shadow + plain.format(a)},
                          {"tests/a.rs": shadow + plain.format("    let y = 2;\n" + a)})
        self.assert_clean({"tests/a.rs": plain.format(a)}, {"tests/a.rs": "use std::vec;\n" + dbg})

    def test_every_written_form_of_a_diverging_statement_ends_the_block(self):
        panics, plain, a = self.R9_PANICS, self.R9_PLAIN, self.R9_ASSERT
        boom = '    panic!("boom");\n'
        cases = [(label, panics.format(a + boom), panics.format(stop + a)) for label, stop in (
            ("r9_brace_panic", '    panic! { "boom" }\n'),
            ("r9_block_panic", '    { panic!("boom"); }\n'),
            ("r9_let_panic", '    let _: () = panic!("boom");\n'),
            ("r9_panic_any", '    std::panic::panic_any("boom");\n'),
            ("r9_iftrue_panic", '    if true { panic!("boom"); }\n'),
            ("r9_std_panic", '    std::panic!("boom");\n'),
        )]
        cases += [(label, use + plain.format(a), use + plain.format(stop + a)) for label, use, stop in (
            ("r9_exit_use", "use std::process::exit;\n", "    exit(0);\n"),
            ("r9_exit_alias", "use std::process::exit as quit;\n", "    quit(0);\n"),
            ("r9_exit_braces", "use std::process::{self, exit as bye};\n", "    bye(0);\n"),
            ("r9_exit_let", "", "    let _ = std::process::exit(0);\n"),
            ("r9_exit_rooted", "", "    ::std::process::exit(0);\n"),
            ("r9_resume_unwind", "use std::panic::resume_unwind;\n", "    resume_unwind(Box::new(1));\n"),
        )]
        self.r9_flags(cases)
        for base, head in (
            (panics.format(a + boom), panics.format(a + "    let y = 2;\n" + boom)),
            (plain.format(a), plain.format("    match x {\n        1 => {}\n        _ => {\n            unreachable!();\n"
                                           "        }\n    }\n" + a)),
            (plain.format(a), plain.format('    let f = || {\n        panic!("no");\n    };\n    let _ = f;\n' + a)),
            (plain.format(a), plain.format('    if x == 2 { panic!("boom"); }\n' + a)),
        ):
            self.assert_clean({"tests/a.rs": base}, {"tests/a.rs": head})

    def test_reformatted_messages_generics_and_plain_macros_stay_clean(self):
        plain, a = self.R9_PLAIN, self.R9_ASSERT
        f = "fn f<T>(t: T) -> T { t }\n"
        for base, head in (
            (plain.format('    assert_eq!(x, 1, "x was {}", x);\n'),
             plain.format('    assert_eq!(\n        x,\n        1,\n        "x was {}",\n        x\n    );\n')),
            (plain.format("    assert_eq!(f::<u8>(x as u8), 1);\n") + f,
             plain.format("    let y = 0;\n    assert_eq!(f::<u8>(x as u8), 1);\n") + f),
            (plain.format("    assert_eq!(g::<u8, u8>(x), 1);\n") + "fn g<A, B>(x: i32) -> i32 { x }\n",
             plain.format("    let z = 2;\n    assert_eq!(g::<u8, u8>(x), 1);\n") + "fn g<A, B>(x: i32) -> i32 { x }\n"),
            (plain.format(a), plain.format("    let v = vec![1, 2];\n    assert_eq!(v.len(), 2);\n" + a)),
            (plain.format(a), "fn dbg() {}\n" + plain.format("    dbg();\n    dbg!(assert_eq!(x, 1));\n")),
        ):
            self.assert_clean({"tests/a.rs": base}, {"tests/a.rs": head})

    def test_the_mod_cache_survives_timeouts_and_alarms(self):
        driver = """
import json, os, runpy, signal, subprocess, sys
script, repo, venv = sys.argv[1:4]
os.chdir(repo)
os.environ["LANGSPAN_TEST_INTEGRITY_VENV"] = venv
mod = runpy.run_path(script)
g = mod["parse_rust_findings"].__globals__
cache = os.path.join(venv, "mods-cache.json")
model_class = g["RustModel"]
real_compiled = model_class.compiled
passes = []
def compiled(self, *args):
    passes.append(args[0])
    if len(passes) == 2:
        raise g["ParseTimeout"]("timed out during the head pass")
    return real_compiled(self, *args)
model_class.compiled = compiled
try:
    g["parse_rust_findings"]("base")
except g["ParseTimeout"]:
    pass
model_class.compiled = real_compiled
warm = model_class(cache)
print(len(warm.mods))
warm.compiled("base", g["Side"](strict=False))
print(warm.dirty)
def ring(*args):
    raise RuntimeError("alarm")
signal.signal(signal.SIGALRM, ring)
warm.mods.update({str(i): [] for i in range(300000)})
warm.used.update(warm.mods)
for _ in range(20):
    warm.dirty = True
    signal.setitimer(signal.ITIMER_REAL, 0.003)
    try:
        warm.save()
    except RuntimeError:
        pass
    signal.setitimer(signal.ITIMER_REAL, 0)
print(sorted(n for n in os.listdir(venv) if n.endswith(".tmp")))
print(json.load(open(cache))["version"] == warm.version)
"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            venv, repo = root / "venv", root / "repo"
            venv.mkdir()
            for entry in ("bin", "lib", "pyvenv.cfg"):
                (venv / entry).symlink_to(VENV / entry)
            repo.mkdir()
            git(repo, "init", "-q", "-b", "main")
            (repo / "src").mkdir()
            (repo / "src/lib.rs").write_text("mod a;\nmod b;\n", encoding="utf-8")
            (repo / "src/a.rs").write_text("mod c;\n", encoding="utf-8")
            (repo / "src/b.rs").write_text(T2, encoding="utf-8")
            git(repo, "add", "-A")
            git(repo, "commit", "-qm", "base")
            git(repo, "tag", "base")
            (repo / "src/b.rs").write_text("// gone\n", encoding="utf-8")
            git(repo, "commit", "-qam", "head")
            res = subprocess.run(
                [str(VENV / "bin" / "python"), "-I", "-B", "-c", driver, str(SCRIPT), str(repo), str(venv)],
                capture_output=True,
                text=True,
                check=False,
            )
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(res.stdout.split(), ["3", "False", "[]", "True"])
    def test_dead_code_around_assertions_is_caught_by_the_parse_engine(self):
        heads = {
            "early_return": T2.replace("    let x = 1;\n", "    return;\n    let x = 1;\n"),
            "nested_fn": "#[test]\nfn t() {\n    let x = 1;\n    fn never(x: i32) {\n    assert_eq!(x, 1);\n    assert!(x > 0);\n    }\n}\n",
            "if_not_true": "#[test]\nfn t() {\n    let x = 1;\n    if !true {\n    assert_eq!(x, 1);\n    assert!(x > 0);\n    }\n}\n",
        }
        for label, head in heads.items():
            with self.subTest(label):
                self.assertEqual(verdicts({"tests/a.rs": T2}, {"tests/a.rs": head}), (2, 2, 0))
        with self.subTest("cfg_not_test"):
            self.assertEqual(verdicts({"tests/a.rs": T2}, {"tests/a.rs": "#[cfg(not(test))]\n" + T2}), (1, 1, 0))

    def test_only_the_pinned_parser_versions_are_used(self):
        probe = (
            "import runpy, sys\n"
            "mod = runpy.run_path(sys.argv[1])\n"
            "print(mod['parser_problem']())\n"
            "mod['PINS']['tree-sitter'] = '0.0.1'\n"
            "print(mod['parser_problem']())\n"
        )
        res = subprocess.run(
            [str(VENV / "bin" / "python"), "-I", "-B", "-c", probe, str(SCRIPT)],
            capture_output=True,
            text=True,
            check=True,
        )
        self.assertEqual(res.stdout.splitlines(), ["None", "tree-sitter 0.27.0 is installed, but 0.0.1 is pinned"])

class CountsMode(unittest.TestCase):
    def test_counts_mode_unchanged(self):
        with tempfile.TemporaryDirectory() as td:
            log = Path(td) / "out.log"
            log.write_text("Summary [ 1.0s] 3 tests run: 3 passed, 0 skipped\n", encoding="utf-8")
            ok = subprocess.run(
                [sys.executable, "-I", "-B", str(SCRIPT), "counts", str(log), "--summaries", "1"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)
            self.assertIn("3 passed, 0 not passed", ok.stdout)
            log.write_text("Summary [ 0.0s] 0 tests run: 0 passed, 0 skipped\n", encoding="utf-8")
            bad = subprocess.run(
                [sys.executable, "-I", "-B", str(SCRIPT), "counts", str(log), "--summaries", "1"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
            self.assertIn("failed or ran zero tests", bad.stdout)


if __name__ == "__main__":
    unittest.main()
