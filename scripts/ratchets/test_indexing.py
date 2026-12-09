"""Unit tests of the unchecked indexing and slicing ratchet.

    python3 -I -B scripts/ratchets/test_indexing.py
"""
import os
import sys
import time
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class Indexing(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "fn f(v: &[u8]) -> u8 {\n    v[0] + v[1..][0]\n}\n")
        self.ws.write("src/b.rs", "")
        self.ws.record("src/a.rs", "src/b.rs")

    def test_the_fixture_counts_index_and_slice_expressions_only(self):
        with open(os.path.join(HERE, "fixtures", "indexing.rs"), encoding="utf-8") as f:
            self.assertEqual(ratchets.Source(f.read()).indexing(), (6, 3))

    def test_indexing_a_string_literal_counts(self):
        src = (
            "fn f(i: usize) -> u8 {\n"
            '    let a = b"abc"[i];\n'
            '    let b = &"abc"[..i];\n'
            '    let c = r"abc"[..i].len();\n'
            '    let d = br#"a"b"#[i];\n'
            '    let e = &"a\\"[b"[i..];\n'
            '    let f = ["x"];\n'
            "    let g = 'x';\n"
            "    a + d\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (2, 3))

    def test_marking_literals_for_indexing_leaves_other_measures_alone(self):
        src = 'pub extern "C" fn f() -> u8 {\n    b"x"[0]\n}\n'
        source = ratchets.Source(src)
        self.assertEqual(source.functions(), {"f": 3})
        self.assertEqual(source.pub_items(), 1)
        self.assertEqual(source.indexing(), (1, 0))

    def test_indexing_across_a_comment_counts(self):
        src = (
            "fn f(v: &[u8], i: usize) -> u8 {\n"
            "    let a = v /* element */ [i];\n"
            "    let b = f(v, i) /* a /* b */ */ [..i];\n"
            "    let c = v[0] /** doc */ [1..];\n"
            '    let d = b"ab" /* c */ [i];\n'
            "    let e = v.get(i)? /* c */ /* d */ [0];\n"
            "    let g = v // line\n"
            "        [i];\n"
            "    a + e + g\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (5, 2))

    def test_a_comment_before_an_array_or_slice_pattern_is_not_indexing(self):
        src = (
            "fn f(v: &mut /* c */ [u8]) -> /* c */ [u8; 2] {\n"
            "    let /* c */ [a, b] = [1, 2];\n"
            "    let x = /* c */ [a, b];\n"
            "    for y in /* c */ [a, b] {}\n"
            "    match /* c */ [a, b] { _ => {} }\n"
            "    if let /* c */ [_] = v {}\n"
            "    return /* c */ [a, b];\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))

    def test_every_keyword_that_starts_an_array_type_or_pattern_after_a_comment(self):
        src = (
            "impl<T> Tr for /* c */ [T] where /* c */ [T; 1]: Sized {}\n"
            "fn f(p: *const /* c */ [u8], q: *mut /* c */ [u8]) {\n"
            "    for /* rows */ [a, b] in [[1, 2]] {}\n"
            "    while let /* c */ [_] = [0] { break /* c */ [0]; }\n"
            "    let _ = loop { break /* c */ [1]; };\n"
            "    if /* c */ [1] == [1] {}\n"
            "    match /* c */ [1] { /* c */ [_] => {} }\n"
            "    const /* c */ X: [u8; 1] = [0];\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))

    def test_a_raw_identifier_spelled_as_a_keyword_is_an_operand(self):
        src = (
            "fn f(i: usize) -> u8 {\n"
            "    let r#match = [1, 2];\n"
            "    let r#for = [1, 2];\n"
            "    let a = r#match[i];\n"
            "    let b = r#for /* c */ [i];\n"
            "    let c = &r#in[..i];\n"
            "    let d = r#let /* c */ [1..];\n"
            "    a + b\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (2, 2))

    def test_a_lifetime_or_label_before_a_comment_is_not_an_operand(self):
        src = (
            "pub fn f(v: &'static /* bytes */ [u8]) {}\n"
            "fn g<'a>(v: &'a /* c */ [u8], w: &'a1 /* c */ [u8]) {}\n"
            "fn h() -> [u8; 1] {\n"
            "    'out: loop { break 'out /* result */ [1]; }\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))

    def test_an_attribute_before_a_comment_is_not_an_operand(self):
        src = (
            "fn f(v: [u8; 2]) {\n"
            "    match v { #[allow(unused_variables)] /* row */ [a, b] => {} }\n"
            "    match v { #[cfg_attr(all(), allow(unused))] /* c */ [a, _] => {} }\n"
            '    #[doc = "x[1]"] /* c */ [1, 2];\n'
            "    #[rustfmt::skip] /* c */ [1, 2];\n"
            "    let _ = vec![#[allow(unused)] /* c */ [1]];\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))

    def test_an_attribute_with_a_comment_inside_its_opening_is_not_an_operand(self):
        src = (
            "fn f(v: [u8; 2]) {\n"
            "    #![allow(unused)]\n"
            "    # /* c */ [rustfmt::skip] /* c */ [1, 2];\n"
            "    match v { # /* c */ [allow(unused)] /* row */ [a, b] => {} }\n"
            "    #! /* c */ [allow(unused)] /* c */ [1, 2];\n"
            "    # /* c */ ! /* c */ [allow(unused)] /* c */ [1, 2];\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))

    def test_a_long_comment_after_an_operand_is_read_in_linear_time(self):
        src = "fn f(a: u8) -> u8 {\n    a /* " + "c " * 50000 + "*/\n}\n"
        started = time.monotonic()
        self.assertEqual(ratchets.Source(src).indexing(), (0, 0))
        self.assertLess(time.monotonic() - started, 5)
        self.assertEqual(ratchets.Source("fn f() { a /* c */ [0]; b [0]; }\n").indexing(), (1, 0))

    def test_a_bracket_that_closes_an_expression_before_a_comment_is_an_operand(self):
        src = (
            "fn f(x: [[u8; 2]; 2], i: usize) -> u8 {\n"
            "    let a = [1, 2] /* c */ [i];\n"
            "    let b = x[0] /* c */ [1];\n"
            "    let c = &x[0] /* c */ [..i];\n"
            "    a + b\n"
            "}\n"
        )
        self.assertEqual(ratchets.Source(src).indexing(), (4, 1))

    def test_marking_a_comment_keeps_its_lines(self):
        marked = ratchets.strip("a /* x\ny */ b // z\n", mark=True)
        self.assertEqual(marked, "a " + "\x01" * 4 + "\n" + "\x01" * 4 + " b " + "\x01" * 4 + "\n")

    def test_marking_an_unterminated_string_keeps_its_lines(self):
        self.assertEqual(ratchets.strip('x = "a\n', mark=True), "x =   \n")

    def test_recording_writes_both_counts(self):
        self.assertEqual(self.ws.baseline("src/a.rs"), "index\t2\nslice\t1\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_new_index_fails_for_its_crate(self):
        self.ws.write("src/b.rs", "fn g(v: &[u8]) -> u8 {\n    v[2]\n}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crate langspan: 3 index expressions, baseline 2, 1 more", failures[0])
        self.assertIn("src/b.rs 1 (baseline 0)", failures[0])
        self.assertIn("Use `.get(i)`", failures[0])

    def test_a_new_slice_fails_for_its_crate(self):
        self.ws.write("crates/core/src/lib.rs", "fn g(s: &str) -> &str {\n    &s[1..]\n}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crate core: 1 slice expressions, baseline 0, 1 more", failures[0])

    def test_indexing_in_tests_is_not_counted(self):
        self.ws.write("src/b.rs", "#[cfg(test)]\nmod tests {\n    fn t(v: &[u8]) -> u8 {\n        v[0]\n    }\n}\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_moving_indexing_between_files_passes_and_removing_it_tightens(self):
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "fn f(v: &[u8]) -> u8 {\n    v[0] + v[1..][0]\n}\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "fn f(v: &[u8]) -> u8 {\n    v[0]\n}\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("crate langspan: 1 index expressions, baseline 2", improvements[0])
        self.assertIn("crate langspan: 0 slice expressions, baseline 1", improvements[1])
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "index\t1\n")
        self.assertEqual(self.ws.check(), ([], []))


if __name__ == "__main__":
    unittest.main()
