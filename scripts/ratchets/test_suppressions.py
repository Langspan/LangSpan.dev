"""Unit tests of the lint suppression ratchet.

    python3 -I -B scripts/ratchets/test_suppressions.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, git, ratchets  # noqa: E402 imported after the sys.path insert above


class Suppressions(unittest.TestCase):
    SOURCE = (
        "#![allow(clippy::ptr_arg)]\n"
        "#![expect(clippy::too_many_arguments)]\n"
        "#[allow(dead_code)]\n"
        "fn one() {}\n"
        "#[expect(unused_variables)]\n"
        "fn two(x: u8) {}\n"
        "#[allow(clippy::too_many_arguments, clippy::ptr_arg)]\n"
        "fn three() {\n"
        '    let s = "#[allow(dead_code)]";\n'
        '    let r = r#"#![expect(unused)]"#;\n'
        "    // #[allow(dead_code)]\n"
        "    /* #[expect(unused)] */\n"
        "}\n"
        "#[cfg(test)]\nmod tests {\n    #[allow(dead_code)]\n    fn helper() {}\n}\n"
    )

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", self.SOURCE)
        self.ws.write("src/b.rs", "")
        self.ws.write("tests/integration.rs", "#[allow(dead_code)]\nfn helper() {}\n")
        self.ws.write(ratchets.SUPPRESSIONS, "langspan\t5\ncore\t0\ntests\t2\n")

    def test_the_fixture_counts_production_and_test_code_against_their_own_rows(self):
        self.assertEqual(ratchets.Source(self.SOURCE).suppressions(), 5)
        self.assertEqual(ratchets.Source(self.SOURCE).test_suppression_lines(), [16])
        self.assertEqual(ratchets.test_suppression_sites(ratchets.Workspace(self.ws.root)),
                         {"src/a.rs": [16], "tests/integration.rs": [1]})
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_planted_test_suppression_fails_against_the_test_code_row(self):
        git(self.ws.root, "init", "-q")
        git(self.ws.root, "add", "-A")
        git(self.ws.root, "commit", "-q", "-m", "base")
        self.ws.write("tests/integration.rs", "#[allow(dead_code)]\nfn helper() {}\n#[expect(unused)]\nfn more() {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("test code: 3 lint suppressions, cap 2, 1 more; new: tests/integration.rs:3", failures[0])
        self.assertNotIn("crate langspan", failures[0])

    def test_a_cfg_attr_test_suppression_counts_as_test_code_not_production(self):
        git(self.ws.root, "init", "-q")
        git(self.ws.root, "add", "-A")
        git(self.ws.root, "commit", "-q", "-m", "base")
        self.ws.write("src/b.rs", "#[cfg_attr(test, allow(dead_code))]\nfn only_tests_call_it() {}\n")
        self.ws.write("tests/integration.rs", "#[allow(dead_code)]\nfn helper() {}\n#[cfg_attr(test, expect(unused))]\nfn more() {}\n")
        self.assertEqual(ratchets.Source("#[cfg_attr(test, allow(dead_code))]\nfn f() {}\n").suppressions(), 0)
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("test code: 4 lint suppressions, cap 2, 2 more; new: src/b.rs:1, tests/integration.rs:3", failures[0])
        self.assertNotIn("crate langspan", failures[0])

    def test_test_modules_benches_and_crate_tests_count_and_fixtures_do_not(self):
        self.ws.write("src/b.rs", "#[cfg(test)]\nmod b_tests;\n")
        self.ws.write("src/b/b_tests.rs", "#[allow(dead_code)]\nfn h() {}\n")
        self.ws.write("benches/speed.rs", "#![allow(unused)]\n")
        self.ws.write("crates/core/tests/it.rs", "#[expect(dead_code)]\nfn h() {}\n")
        self.ws.write("tests/fixtures/sample.rs", "#[allow(dead_code)]\nfn h() {}\n")
        sites = ratchets.test_suppression_sites(ratchets.Workspace(self.ws.root))
        self.assertEqual(sorted(sites), ["benches/speed.rs", "crates/core/tests/it.rs", "src/a.rs",
                                         "src/b/b_tests.rs", "tests/integration.rs"])
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("test code: 5 lint suppressions, cap 2, 3 more", failures[0])

    def test_without_a_tests_row_test_code_allows_none(self):
        self.ws.write(ratchets.SUPPRESSIONS, "langspan\t5\ncore\t0\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("test code: 2 lint suppressions, cap 0, 2 more", failures[0])

    def test_removing_a_test_suppression_tightens_the_tests_row_and_never_raises_it(self):
        self.ws.write("tests/integration.rs", "fn helper() {}\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn("test code: 1 lint suppressions, cap 2", improvements[0])
        self.ws.tighten(ratchets.SUPPRESSIONS)
        with open(os.path.join(self.ws.root, ratchets.SUPPRESSIONS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "langspan\t5\ncore\t0\ntests\t1\n")
        self.ws.write("tests/integration.rs", "#[allow(dead_code)]\nfn helper() {}\n")
        self.ws.tighten(ratchets.SUPPRESSIONS)
        with open(os.path.join(self.ws.root, ratchets.SUPPRESSIONS), encoding="utf-8") as f:
            self.assertIn("tests\t1\n", f.read())

    def test_comments_and_strings_do_not_count_and_inner_expect_counts(self):
        ignored = (
            "// #[allow(dead_code)]\n"
            "/* #![expect(unused)] */\n"
            'fn f() { let _ = ("#[allow(unused)]", r#"#![expect(dead_code)]"#); }\n'
        )
        self.assertEqual(ratchets.Source(ignored).suppressions(), 0)
        self.assertEqual(ratchets.Source("#![expect(clippy::type_complexity)]\n").suppressions(), 1)

    def test_planted_suppression_fails_and_removing_it_passes(self):
        self.ws.write("src/b.rs", "#[allow(dead_code)]\nfn extra() {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("crate langspan: 6 lint suppressions, cap 5, 1 more", failures[0])
        self.assertIn("src/b.rs:1", failures[0])
        self.ws.write("src/b.rs", "")
        self.assertEqual(self.ws.check(), ([], []))

    def test_planted_suppression_in_git_repo_names_new_site(self):
        git(self.ws.root, "init", "-q")
        git(self.ws.root, "add", "-A")
        git(self.ws.root, "commit", "-q", "-m", "base")
        self.ws.write("src/b.rs", "fn keep() {}\n#[allow(dead_code)]\nfn extra() {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("new: src/b.rs:2", failures[0])
        self.assertNotIn("src/a.rs", failures[0])

    def test_a_crate_without_a_row_allows_none(self):
        self.ws.write(ratchets.SUPPRESSIONS, "langspan\t5\ntests\t2\n")
        self.ws.write("crates/core/src/lib.rs", "#![expect(dead_code)]\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("crate core: 1 lint suppressions, cap 0, 1 more", failures[0])
        self.assertIn("crates/core/src/lib.rs:1", failures[0])

    def test_removing_suppressions_can_be_tightened_and_never_raises(self):
        self.ws.write("src/a.rs", "#![allow(clippy::ptr_arg)]\n#[expect(dead_code)]\nfn one() {}\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 2, improvements)
        self.assertIn("crate langspan: 2 lint suppressions, cap 5", improvements[0])
        self.assertIn(f"--tighten {ratchets.SUPPRESSIONS}", improvements[0])
        self.assertIn("test code: 1 lint suppressions, cap 2", improvements[1])
        self.ws.tighten(ratchets.SUPPRESSIONS)
        with open(os.path.join(self.ws.root, ratchets.SUPPRESSIONS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "langspan\t2\ncore\t0\ntests\t1\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "#[allow(dead_code)]\nfn extra() {}\n")
        self.ws.tighten(ratchets.SUPPRESSIONS)
        with open(os.path.join(self.ws.root, ratchets.SUPPRESSIONS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "langspan\t2\ncore\t0\ntests\t1\n")
        self.assertEqual(len(self.ws.check()[0]), 1)

    def test_cfg_attr_counts_production_predicates_and_exempts_exact_test(self):
        self.ws.write("src/b.rs", "#[cfg_attr(not(test), allow(dead_code))]\nfn extra() {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("crate langspan: 6 lint suppressions, cap 5, 1 more", failures[0])
        self.assertIn("src/b.rs:1", failures[0])

        self.ws.write(
            "src/b.rs",
            "#[cfg_attr(test, allow(dead_code))]\n"
            "fn test_only() {}\n"
            "#![cfg_attr(test, expect(unused))]\n"
            "#[cfg_attr(not(test), derive(Debug))]\n"
            "struct S;\n",
        )
        failures, improvements = self.ws.check()
        self.assertEqual(improvements, [])
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("test code: 4 lint suppressions, cap 2, 2 more", failures[0])
        self.assertNotIn("crate langspan", failures[0])

        cases = [
            ("#[cfg_attr(not(test), allow(dead_code))]\nfn f() {}\n", 1),
            ("#![cfg_attr(all(), expect(unused))]\n", 1),
            ("#[cfg_attr(any(test, unix), allow(dead_code))]\nfn f() {}\n", 1),
            ("#[cfg_attr(all(test, unix), allow(dead_code))]\nfn f() {}\n", 1),
            ("#[cfg_attr(test, allow(dead_code))]\nfn f() {}\n", 0),
            ("#![cfg_attr( test , expect(dead_code) )]\n", 0),
            ("#[cfg_attr(not(test), cfg_attr(all(), allow(dead_code)))]\nfn f() {}\n", 1),
            ("#[cfg_attr(not(test), cfg_attr(test, allow(dead_code)))]\nfn f() {}\n", 0),
            ("#[cfg_attr(test, cfg_attr(not(test), allow(dead_code)))]\nfn f() {}\n", 0),
            ('#[cfg_attr(feature = "x", allow(dead_code))]\nfn f() {}\n', 1),
        ]
        for text, want in cases:
            with self.subTest(text=text):
                self.assertEqual(ratchets.Source(text).suppressions(), want)

    def test_multiline_cfg_attr_counts_once_per_suppression_attribute(self):
        multi = (
            "#[cfg_attr(\n"
            "    not(test),\n"
            "    derive(Debug),\n"
            "    allow(dead_code, unused_variables),\n"
            "    expect(clippy::too_many_arguments),\n"
            ")]\n"
            "fn f() {}\n"
        )
        source = ratchets.Source(multi)
        self.assertEqual(source.suppressions(), 2)
        self.assertEqual(source.suppression_lines(), [4, 5])

        inner_multi = (
            "#![cfg_attr(\n"
            "    all(),\n"
            "    allow(clippy::ptr_arg),\n"
            "    allow(dead_code),\n"
            ")]\n"
        )
        self.assertEqual(ratchets.Source(inner_multi).suppressions(), 2)

        test_multi = (
            "#[cfg_attr(\n"
            "    test,\n"
            "    allow(dead_code),\n"
            "    expect(unused),\n"
            ")]\n"
            "fn f() {}\n"
        )
        self.assertEqual(ratchets.Source(test_multi).suppressions(), 0)

    def test_a_malformed_row_names_the_line(self):
        self.ws.write(ratchets.SUPPRESSIONS, "langspan 5\n")
        with self.assertRaisesRegex(ratchets.RatchetError, "suppressions.tsv:1: expected"):
            self.ws.check()


if __name__ == "__main__":
    unittest.main()
