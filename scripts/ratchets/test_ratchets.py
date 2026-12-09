"""Unit tests of scripts/ratchets.py on small workspaces.

    python3 -I -B -m unittest discover -s scripts/ratchets -p 'test_*.py'
"""
import contextlib
import io
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import ratchets  # noqa: E402 imported after the sys.path insert above


def fn(name, body_lines, vis="pub "):
    body = "".join("    let _ = 0;\n" for _ in range(body_lines - 2))
    return f"{vis}fn {name}() {{\n{body}}}\n"


class Workspace:
    """A temporary workspace: a `langspan` crate in src/ and a `core` crate."""

    def __init__(self, test):
        self.dir = tempfile.TemporaryDirectory()
        test.addCleanup(self.dir.cleanup)
        self.root = self.dir.name
        self.write("Cargo.toml", '[package]\nname = "langspan"\n')
        self.write("crates/core/Cargo.toml", '[package]\nname = "core"\n')
        self.write("src/lib.rs", "mod a;\nmod b;\n")
        self.write("crates/core/src/lib.rs", "")

    def write(self, path, text):
        full = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(text)

    def remove(self, path):
        os.remove(os.path.join(self.root, path))

    def baseline(self, path):
        full = ratchets._baseline_path(self.root, path)
        if not os.path.exists(full):
            return None
        with open(full, encoding="utf-8") as f:
            return f.read()

    def check(self):
        return ratchets.check(self.root)

    def record(self, *paths):
        for path in paths:
            ratchets.record(self.root, path)

    def tighten(self, path):
        ratchets.tighten(self.root, path)


class Lexing(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(HERE, "fixtures", "lexing.rs"), encoding="utf-8") as f:
            self.source = ratchets.Source(f.read())

    def test_test_items_are_not_production_code(self):
        self.assertEqual(self.source.production_lines(), 38 - 11)
        self.assertEqual(self.source.test_modules, ["split_tests"])

    def test_functions_ignore_braces_in_strings_comments_and_chars(self):
        self.assertEqual(self.source.functions(), {"hidden": 1, "strings": 8, "borrowed": 3})

    def test_pub_counts_declared_items_only(self):
        self.assertEqual(self.source.pub_items(), 5)


class FileSize(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)

    def test_a_new_file_under_the_limit_needs_no_baseline(self):
        self.ws.write("src/a.rs", "\n" * ratchets.MAX_FILE_LINES)
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_new_file_over_the_limit_fails_with_the_excess_and_the_fix(self):
        self.ws.write("src/a.rs", "\n" * (ratchets.MAX_FILE_LINES + 7))
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("src/a.rs: 1507 production lines, over the 1500-line limit by 7", failures[0])
        self.assertIn("split it", failures[0])
        self.assertIn("--record src/a.rs", failures[0])

    def test_inline_tests_do_not_count(self):
        tests = "#[cfg(test)]\nmod tests {\n" + "\n" * 2000 + "}\n"
        self.ws.write("src/a.rs", "fn a() {}\n" + tests)
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_baselined_file_may_shrink_but_not_grow(self):
        self.ws.write("src/a.rs", "\n" * 2000)
        self.ws.record("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "lines\t2000\n")
        self.ws.write("src/a.rs", "\n" * 2003)
        failures, _ = self.ws.check()
        self.assertIn("2003 production lines, over baseline 2000 by 3", failures[0])
        self.ws.write("src/a.rs", "\n" * 1900)
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("--tighten src/a.rs", improvements[0])
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "lines\t1900\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_tightening_under_the_limit_drops_the_baseline(self):
        self.ws.write("src/a.rs", "\n" * 2000)
        self.ws.record("src/a.rs")
        self.ws.write("src/a.rs", "\n" * 10)
        self.ws.tighten("src/a.rs")
        self.assertIsNone(self.ws.baseline("src/a.rs"))

    def test_tightening_never_raises(self):
        self.ws.write("src/a.rs", "\n" * 2000)
        self.ws.record("src/a.rs")
        self.ws.write("src/a.rs", "\n" * 2100)
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "lines\t2000\n")

    def test_the_baseline_of_a_deleted_file_is_removed_by_tightening(self):
        self.ws.write("src/a.rs", "\n" * 2000)
        self.ws.record("src/a.rs")
        self.ws.remove("src/a.rs")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("no longer measured", improvements[0])
        self.ws.tighten("src/a.rs")
        self.assertIsNone(self.ws.baseline("src/a.rs"))


class FunctionLength(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)

    def test_a_new_long_function_fails(self):
        self.ws.write("src/a.rs", fn("long", 151, vis=""))
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("fn long is 151 lines, over the 150-line limit by 1", failures[0])

    def test_a_long_test_function_is_not_measured(self):
        self.ws.write("src/a.rs", "#[cfg(test)]\nmod tests {\n" + fn("golden", 400) + "}\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_baselined_function_may_shrink_but_not_grow(self):
        self.ws.write("src/a.rs", fn("long", 200, vis=""))
        self.ws.record("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "fn\tlong\t200\n")
        self.ws.write("src/a.rs", fn("long", 205, vis=""))
        self.assertIn("over baseline 200 by 5", self.ws.check()[0][0])
        self.ws.write("src/a.rs", fn("long", 180, vis=""))
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("fn long is 180 lines, baseline 200", improvements[0])
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "fn\tlong\t180\n")
        self.ws.write("src/a.rs", "")
        self.ws.tighten("src/a.rs")
        self.assertIsNone(self.ws.baseline("src/a.rs"))


class PublicSurface(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "pub fn one() {}\npub struct Two;\n")
        self.ws.write("src/b.rs", "")
        self.ws.record("src/a.rs", "src/b.rs")

    def test_a_new_pub_item_fails_for_its_crate(self):
        self.ws.write("src/b.rs", "pub fn three() {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crate langspan: 3 pub items, baseline 2, 1 more", failures[0])
        self.assertIn("src/b.rs 1 (baseline 0)", failures[0])

    def test_re_exports_and_crate_visibility_are_not_counted(self):
        self.ws.write("src/b.rs", "pub use crate::a::one;\npub(crate) fn three() {}\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_other_crates_have_their_own_allowance(self):
        self.ws.write("crates/core/src/lib.rs", "pub fn core() {}\n")
        failures, _ = self.ws.check()
        self.assertIn("crate core: 1 pub items, baseline 0", failures[0])

    def test_moving_a_pub_item_between_files_passes_and_keeps_the_allowance(self):
        self.ws.write("src/a.rs", "pub fn one() {}\n")
        self.ws.write("src/b.rs", "pub struct Two;\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.check(), ([], []))

    def test_removing_a_pub_item_can_be_tightened(self):
        self.ws.write("src/a.rs", "pub fn one() {}\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("crate langspan: 1 pub items, baseline 2", improvements[0])
        self.ws.tighten("src/a.rs")
        self.assertEqual(self.ws.baseline("src/a.rs"), "pub\t1\n")


class PublicFields(unittest.TestCase):
    STRUCT = (
        "pub struct S {\n    pub a: u8,\n    pub(crate) b: u8,\n    // pub c: u8,\n    pub d: Vec<u8>,\n}\n"
        "pub struct T {\n    pub e: u8,\n}\n"
    )

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("crates/core/src/lib.rs", self.STRUCT)
        self.ws.write("scripts/ratchets/baseline/crates/core/src/lib.rs.tsv", "pub\t2\nfields\tS\t2\n")

    def test_pub_fields_count_only_that_structs_pub_fields(self):
        source = ratchets.Source(self.STRUCT)
        self.assertEqual((source.pub_fields("S"), source.pub_fields("T")), (2, 1))
        self.assertIsNone(source.pub_fields("U"))

    def test_a_new_pub_field_fails(self):
        self.ws.write("crates/core/src/lib.rs", self.STRUCT.replace("pub(crate) b", "pub b"))
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crates/core/src/lib.rs: struct S has 3 pub fields, baseline 2", failures[0])

    def test_a_field_made_crate_private_tightens_and_never_raises(self):
        self.ws.write("crates/core/src/lib.rs", self.STRUCT.replace("pub a", "pub(crate) a"))
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertIn("struct S has 1 pub fields, baseline 2", improvements[0])
        self.ws.tighten("crates/core/src/lib.rs")
        self.assertEqual(self.ws.baseline("crates/core/src/lib.rs"), "pub\t2\nfields\tS\t1\n")
        self.ws.write("crates/core/src/lib.rs", self.STRUCT)
        self.ws.tighten("crates/core/src/lib.rs")
        self.assertIn("fields\tS\t1\n", self.ws.baseline("crates/core/src/lib.rs"))

    def test_a_row_at_zero_is_kept(self):
        self.ws.write("crates/core/src/lib.rs", "pub struct S {\n    pub(crate) a: u8,\n}\n")
        self.ws.tighten("crates/core/src/lib.rs")
        self.assertEqual(self.ws.baseline("crates/core/src/lib.rs"), "pub\t1\nfields\tS\t0\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_recording_keeps_the_row_at_the_current_count(self):
        self.ws.write("crates/core/src/lib.rs", self.STRUCT.replace("pub(crate) b", "pub b"))
        self.ws.record("crates/core/src/lib.rs")
        self.assertIn("fields\tS\t3\n", self.ws.baseline("crates/core/src/lib.rs"))

    def test_a_struct_that_is_gone_fails(self):
        self.ws.write("crates/core/src/lib.rs", "pub struct T {\n    pub e: u8,\n}\n")
        failures, _ = self.ws.check()
        self.assertTrue(any("no struct S, which its `fields` row counts" in f for f in failures), failures)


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


class ModuleDependencies(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        self.ws.record("src/b.rs")

    def test_a_new_cycle_fails_on_every_edge_in_it(self):
        self.ws.write("src/b.rs", "pub struct Thing;\nfn f() { crate::a::g() }\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 2)
        self.assertIn("module a now depends on b, a new cycle edge", failures[0])
        self.assertIn("module b now depends on a, a new cycle edge", failures[1])
        self.assertIn("--record src/b.rs", failures[1])

    def test_a_baselined_cycle_passes_and_tightens_once_broken(self):
        self.ws.write("src/b.rs", "pub struct Thing;\nuse crate::{c, a::{g}};\n")
        self.ws.write("src/c.rs", "")
        self.ws.record("src/a.rs", "src/b.rs")
        self.assertEqual(self.ws.baseline("src/b.rs"), "pub\t1\nedge\ta\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 2)
        self.ws.tighten("src/b.rs")
        self.assertEqual(self.ws.baseline("src/b.rs"), "pub\t1\n")

    def test_submodule_files_belong_to_their_module(self):
        self.ws.write("src/b/inner.rs", "fn f() { crate::a::g() }\n")
        failures, _ = self.ws.check()
        self.assertIn("src/b.rs: module b now depends on a", failures[1])

    def test_main_names_library_modules_through_the_crate_name(self):
        self.ws.write("src/main.rs", "use langspan::a;\n")
        self.ws.write("src/a.rs", "use crate::main::x;\n")
        failures, _ = self.ws.check()
        self.assertIn("module a now depends on main", failures[0])

    def test_an_outward_edge_between_marked_layers_fails(self):
        self.ws.write("src/a.rs", "// layer: utility\nuse crate::b::Thing;\n")
        self.ws.write("src/b.rs", "// layer: interface\npub struct Thing;\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("a new outward (utility -> interface) edge", failures[0])

    def test_an_inward_edge_or_an_unmarked_module_passes(self):
        self.ws.write("src/a.rs", "// layer: interface\nuse crate::b::Thing;\n")
        self.ws.write("src/b.rs", "// layer: utility\npub struct Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_an_unknown_layer_is_an_error(self):
        self.ws.write("src/a.rs", "// layer: domain\n")
        with self.assertRaisesRegex(ratchets.RatchetError, "src/a.rs: unknown layer 'domain'"):
            self.ws.check()


class Namespaces(unittest.TestCase):
    """namespaces.tsv, nested paths, lib.rs aliases and role files."""

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "struct Thing;\n")

    def namespaces(self, *rows):
        self.ws.write("scripts/ratchets/namespaces.tsv", "# a comment\n" + "".join(r + "\n" for r in rows))

    def failures(self):
        failures, _ = self.ws.check()
        return failures

    def test_paths_resolve_nested_super_self_and_child_modules(self):
        with open(os.path.join(HERE, "fixtures", "paths.rs"), encoding="utf-8") as f:
            text = ratchets.Source(f.read()).text
        self.assertEqual(
            set(ratchets.named_paths(text, ["hook", "x"], {"k"})),
            {("a", "b"), ("c", "d"), ("e",), ("hook", "f"), ("g", "h"), ("hook", "x"),
             ("m", "n"), ("o",), ("o", "p")},
        )

    def test_a_rename_in_a_use_tree_names_only_its_source(self):
        cases = [
            ("use crate::{b as c};", None, set(), {("b",)}),
            ("use crate::{b::x as c, d};", None, set(), {("b", "x"), ("d",)}),
            ("use crate::{b as _};", None, set(), {("b",)}),
            ("use crate::b::{self as c, y};", None, set(), {("b",), ("b", "y")}),
            ("use crate::{b::{x as c}, d as e};", None, set(), {("b", "x"), ("d",)}),
            ("use crate::{b as k};", ["hook"], {"k"}, {("b",)}),
            ("use self::{k as c};", ["hook"], {"k"}, {("hook", "k")}),
            ("use super::{b as c};", ["hook", "x"], set(), {("hook", "b")}),
            ("use crate::b as c;", None, set(), {("b",)}),
        ]
        for text, module, children, want in cases:
            with self.subTest(text=text):
                self.assertEqual(set(ratchets.named_paths(text, module, children)), want)

    def test_super_and_self_resolve_within_their_inline_module(self):
        cases = [
            ("mod nested { use super::b::T; }", ["a"], {("a", "b")}),
            ("mod nested { use self::b::T; }", ["a"], {("a", "nested")}),
            ("mod nested { use super::super::b::T; }", ["a"], {("b", "T")}),
            ("mod n { mod m { use super::super::b; } }", ["a"], {("a", "b")}),
            ("mod n { fn f() {} }\nuse super::b;", ["a"], {("b",)}),
            ("pub(crate) mod n {}\nmod m { use super::b; }", ["a", "x"], {("a", "x")}),
            ("mod n { use super::b; }", [], {("b",)}),
            ("mod n { use k::x; }\nuse k::y;", ["a"], {("a", "k")}),
        ]
        for text, module, want in cases:
            with self.subTest(text=text):
                self.assertEqual(set(ratchets.named_paths(text, module, {"k"})), want)

    def test_an_inline_module_path_is_not_a_false_outward_edge(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tinterface")
        self.ws.write("src/a.rs", "mod nested {\n    use super::b::Thing;\n}\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/a.rs", "mod nested {\n    use super::super::b::Thing;\n}\n")
        self.assertIn("module a now depends on b, a new outward (utility -> interface) edge",
                      self.failures()[0])

    def test_an_inline_module_in_a_role_file_stays_in_its_role(self):
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "// role: feature\nmod n { use super::y::Y; }\n")
        self.ws.write("src/b/y.rs", "// role: feature\nuse crate::b::x::X;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_rename_to_an_outer_namespace_is_not_an_edge(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility",
                        "namespace\tc\tinterface", "allow\ta\tb")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nmod c;\n")
        self.ws.write("src/c.rs", "")
        self.ws.write("src/a.rs", "use crate::{b as c};\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_layer_comes_from_namespaces_and_an_outward_edge_fails(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tinterface")
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 1)
        self.assertIn("module a now depends on b, a new outward (utility -> interface) edge", failures[0])

    def test_a_same_layer_edge_needs_an_allow_row(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility")
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        self.assertIn("a new same-layer (utility, no `allow a b` row) edge", self.failures()[0])
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "allow\ta\tb")
        self.assertEqual(self.ws.check(), ([], []))

    def test_swarm_cli_cannot_bypass_the_application(self):
        self.ws.write("src/cli/mod.rs", "mod swarm;\n")
        self.ws.write("src/cli/swarm.rs", "use langspan::tmux::Tmux;\n")
        self.assertIn("src/cli/swarm.rs: request terminal handoff through swarm", self.failures())

    def test_host_cannot_decide_member_rebind(self):
        self.ws.write("src/hook.rs", "mod swarm;\n")
        self.ws.write("src/hook/swarm.rs", "use langspan_core::SwarmMemberState;\n")
        self.assertIn("src/hook/swarm.rs: report member and pane through SwarmAttach", self.failures())

    def test_swarm_application_cannot_exec_the_terminal_itself(self):
        self.ws.write("src/swarm.rs", "fn attach(mut cmd: Command) { cmd.exec(); }\n")
        self.assertIn("src/swarm.rs: move interactive exec to the tmux adapter", self.failures())

    def test_an_import_outside_an_only_list_fails(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\tc\t-", "only\tb\tc")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nmod c;\n")
        self.ws.write("src/c.rs", "use crate::b::Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 1)
        self.assertIn("module a now depends on b, a new only-list (b is imported only from c) edge", failures[0])

    def test_a_new_top_level_file_must_be_a_namespace(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\tgone\t-", "role\ta::x\tfeature")
        self.ws.write("src/c.rs", "")
        self.ws.write("src/d/mod.rs", "")
        self.assertEqual(self.failures(), [
            "src/c.rs: c is not a namespace in scripts/ratchets/namespaces.tsv; move it into "
            "a namespace (git mv, with a re-export in lib.rs's compatibility block) or add a "
            "`namespace c LAYER` row",
            "src/d/mod.rs: d is not a namespace in scripts/ratchets/namespaces.tsv; move it into "
            "a namespace (git mv, with a re-export in lib.rs's compatibility block) or add a "
            "`namespace d LAYER` row",
            "scripts/ratchets/namespaces.tsv: namespace gone has no src/gone.rs or "
            "src/gone/mod.rs; delete its rows",
            "scripts/ratchets/namespaces.tsv: role a::x has no src/a/x.rs; delete its row",
        ])

    def test_a_top_level_module_must_be_in_the_architecture_table(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "namespace\tc\tutility",
                        "namespace\td\tinfrastructure", "namespace\te\t-")
        self.ws.write("docs/architecture.md", "# Architecture\n\n### Module map\n\n"
                      "| Layer | Namespace | Holds |\n| --- | --- | --- |\n"
                      "| utility | `a` | `a`, `c` |\n| | `b` | the b things |\n"
                      "| infrastructure | `f` | `f` |\n\n`d` and `e` are named outside the table.\n")
        for name in "abcde":
            self.ws.write(f"src/{name}.rs", "")
        self.assertEqual(self.failures(), [
            "src/d.rs: docs/architecture.md's module map doesn't place d in the infrastructure "
            "layer; move it into a namespace the table lists, or add it to the table",
            "src/e.rs: docs/architecture.md's module map doesn't place e; move it into a namespace "
            "the table lists, or add it to the table",
        ])
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "namespace\tc\tinfrastructure")
        self.ws.remove("src/d.rs")
        self.ws.remove("src/e.rs")
        self.assertEqual(self.failures(), [
            "src/c.rs: docs/architecture.md's module map doesn't place c in the infrastructure "
            "layer; move it into a namespace the table lists, or add it to the table",
        ])

    def test_a_new_top_level_module_of_the_repository_fails_until_the_table_lists_it(self):
        from pathlib import Path

        ws = Workspace(self)
        repo = Path(HERE).parents[1]
        rows = (repo / ratchets.NAMESPACES).read_text()
        ws.write(ratchets.NAMESPACES, rows)
        ws.write(ratchets.ARCHITECTURE, (repo / ratchets.ARCHITECTURE).read_text())
        namespaces = ratchets.parse_namespaces(rows, ratchets.NAMESPACES)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        ws.write("src/lib.rs", "")
        self.assertEqual(ws.check()[0], [])
        ws.write(ratchets.NAMESPACES, rows + "namespace\tplanted\tapplication\n")
        ws.write("src/planted.rs", "")
        self.assertEqual(ws.check()[0], [
            "src/planted.rs: docs/architecture.md's module map doesn't place planted in the "
            "application layer; move it into a namespace the table lists, or add it to the table",
        ])

    def test_a_file_deeper_than_namespace_sub_file_fails(self):
        self.ws.write("src/b/one/two.rs", "")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b/one/two/three.rs", "")
        self.assertEqual(self.failures(), [
            "src/b/one/two/three.rs: deeper than src/<namespace>/<sub>/<file>.rs; "
            "move it up into src/b/one/"
        ])

    def test_an_alias_resolves_to_its_namespace_and_carries_edge_rows(self):
        self.ws.write("src/lib.rs", "mod a;\nmod b;\n// Compatibility aliases\nuse b::c;\n")
        self.ws.write("src/b.rs", "mod c;\n")
        self.ws.write("src/a.rs", "fn g() {}\nuse crate::c::Thing;\n")
        self.ws.write("src/b/c.rs", "struct Thing;\nfn f() { super::super::a::g() }\n")
        failures = self.failures()
        self.assertIn("module a now depends on b, a new cycle edge", failures[0])
        self.assertIn("src/b.rs: module b now depends on a", failures[1])
        self.ws.write("scripts/ratchets/baseline/src/a.rs.tsv", "edge\tc\n")
        self.ws.write("scripts/ratchets/baseline/src/b/c.rs.tsv", "edge\ta\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_an_alias_with_no_users_fails_and_a_test_is_a_user(self):
        self.ws.write("src/lib.rs", "mod a;\nmod b;\npub use b::inner as old;\n")
        self.ws.write("src/b/inner.rs", "")
        self.assertEqual(self.failures(), [
            "src/lib.rs: compatibility alias old (b::inner) has no users; delete it"
        ])
        self.ws.write("tests/uses.rs", "use langspan::old::Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_the_crate_root_and_unit_tests_are_alias_users(self):
        alias = "mod a;\nmod b;\npub use b::inner as old;\n"
        inline_test = "#[cfg(test)]\nmod tests {\n    use crate::old::Thing;\n}\n"
        cases = [
            ("crate path in lib.rs", {"src/lib.rs": alias + "fn f() { crate::old::g() }\n"}),
            ("bare path in lib.rs", {"src/lib.rs": alias + "fn f() { old::g() }\n"}),
            ("inline unit test", {"src/a.rs": inline_test}),
            ("test module file", {"src/a.rs": "#[cfg(test)]\nmod tests;\n",
                                  "src/a/tests.rs": "use crate::old::Thing;\n"}),
            ("unit test in main.rs", {"src/main.rs": inline_test.replace("crate::", "langspan::")}),
        ]
        for name, files in cases:
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/lib.rs", alias)
                ws.write("src/a.rs", "")
                ws.write("src/b.rs", "")
                ws.write("src/b/inner.rs", "")
                for path, text in files.items():
                    ws.write(path, text)
                self.assertEqual(ws.check(), ([], []))

    def test_a_pipeline_naming_an_adapter_fails(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "role\tb::x\tadapter")
        self.ws.write("src/b.rs", "mod x;\nmod y;\nfn run() { x::parse() }\n")
        self.ws.write("src/b/x.rs", "fn parse() {}\n")
        self.ws.write("src/b/y.rs", "")
        self.assertEqual(len(self.failures()), 1)
        self.assertIn("src/b.rs: module b now depends on b::x, a new adapter (a pipeline may not name b::x) edge",
                      self.failures()[0])
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "fn parse() { super::Thing; }\n")
        self.ws.write("src/a.rs", "use crate::b::x::parse;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_role_files_are_nodes_and_a_cycle_between_them_fails(self):
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "// role: feature\nuse super::y::Y;\n")
        self.ws.write("src/b/y/mod.rs", "// role: feature\nuse crate::b::x::X;\n")
        failures = self.failures()
        self.assertIn("src/b/x.rs: module b::x now depends on b::y, a new cycle edge", failures[0])
        self.ws.record("src/b/x.rs")
        self.assertEqual(self.ws.baseline("src/b/x.rs"), "edge\tb::y\n")

    def test_three_component_roles_are_distinct_nodes_and_reject_deeper_roles(self):
        self.namespaces(
            "namespace\thook\tapplication",
            "namespace\tother\tapplication",
            "namespace\tmcp\tinterface",
            "role\thook::watcher\tmodule",
            "role\thook::watcher::turn\tmodule",
            "allow\thook\thook::watcher::turn",
            "allow\thook::watcher\thook::watcher::turn",
            "only\thook\thook\thook::watcher",
        )
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        self.ws.write("src/hook.rs", "mod watcher;\nfn f() { crate::hook::watcher::turn::mark(); }\n")
        self.ws.write("src/hook/watcher.rs", "mod turn;\nfn g() { turn::mark(); }\n")
        self.ws.write("src/hook/watcher/turn.rs", "pub(crate) fn mark() {}\n")
        self.ws.write("src/other.rs", "")
        self.ws.write("src/mcp.rs", "")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook.rs", "mod watcher;\nfn f() { crate::hook::watcher::g(); }\n")
        self.assertIn("module hook now depends on hook::watcher, a new same-layer", "\n".join(self.failures()))
        self.ws.write("src/hook.rs", "mod watcher;\n")
        self.ws.write("src/hook/watcher/turn.rs", "fn mark() { super::g(); crate::other::x(); }\n")
        failures = "\n".join(self.failures())
        self.assertIn("module hook::watcher::turn now depends on hook::watcher, a new cycle", failures)
        self.assertIn("module hook::watcher::turn now depends on other, a new same-layer", failures)
        self.ws.write("src/hook/watcher/turn.rs", "")
        self.ws.write("src/mcp.rs", "fn f() { crate::hook::watcher::turn::mark(); }\n")
        self.assertIn("module mcp now depends on hook::watcher::turn, a new only-list", "\n".join(self.failures()))
        self.namespaces("namespace\ta\t-", "role\ta::b::c::d\tmodule")
        with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: expected"):
            self.ws.check()

    def test_ownership_reads_the_journal_and_the_journal_cannot_call_commit(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            self.ws.write(ratchets.NAMESPACES, policy.read())
        namespaces = ratchets.load_namespaces(self.ws.root)
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        self.ws.write("src/lib.rs", "mod ownership;\n")
        self.ws.write("src/ownership.rs", "pub mod journal;\nuse crate::{ownership::journal::entries_for, ownership::reformat::authors};\n")
        self.assertEqual(ratchets.Workspace(self.ws.root).debt(), {})
        baseline = "baseline/src/ownership/journal.rs.tsv"
        path = os.path.join(HERE, baseline)
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as source:
                self.ws.write("scripts/ratchets/" + baseline, source.read())
        self.assertEqual(self.failures(), [])
        self.ws.write("src/lib.rs", "pub use ownership::commit;\n")
        self.ws.write("src/ownership/journal.rs", "use crate::commit::live_sessions;\n")
        debt = ratchets.Workspace(self.ws.root).debt()
        self.assertEqual(debt["ownership::journal"], {"ownership": "cycle"})
        self.assertIn("module ownership::journal now depends on ownership, a new cycle edge",
                      "\n".join(self.failures()))

    def test_ownership_readers_reject_retired_imports_with_the_repository_baselines(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            self.ws.write(ratchets.NAMESPACES, policy.read())
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        cases = {
            "ownership/adopt": ("ownership::formatter", "ownership::journal"),
            "briefing": ("ownership::formatter", "ownership::journal"),
            "briefing/recent": ("ownership::formatter", "ownership::journal"),
            "briefing/trail": ("ownership::journal",),
            "ownership/formatter": ("commit", "ownership::commit", "ownership::journal", "hook"),
            "hook": ("ownership::adopt", "commit", "ownership::formatter", "ownership::journal", "ownership::lines", "recent", "since",
                     "trail", "ownership::commit", "briefing::recent", "briefing::since", "briefing::trail"),
        }
        for reader in cases:
            self.ws.write(f"src/{reader}.rs", "")
            baseline = f"baseline/src/{reader}.rs.tsv"
            path = os.path.join(HERE, baseline)
            if os.path.isfile(path):
                with open(path, encoding="utf-8") as source:
                    self.ws.write("scripts/ratchets/" + baseline, source.read())
        aliases = {"commit": "ownership", "recent": "briefing", "since": "briefing", "trail": "briefing"}
        self.ws.write("src/lib.rs", "".join(f"pub use {owner}::{name};\n" for name, owner in aliases.items()))
        self.ws.write("src/cli.rs", "use crate::{commit, recent, since, trail};\n")
        self.ws.write("src/hook.rs", "use crate::{ownership::worktree::guard_commit, briefing::context::away_section};\n")
        self.ws.write("src/ownership/formatter.rs", "use crate::ownership::rewrite_hold::assess;\n")
        self.assertEqual(self.failures(), [])
        for reader, targets in cases.items():
            for target in targets:
                with self.subTest(reader=reader, target=target):
                    path = f"src/{reader}.rs"
                    self.ws.write(path, f"use crate::{target};\n")
                    failures = self.failures()
                    self.assertEqual(len(failures), 1, failures)
                    node = {"ownership::commit": "ownership", "briefing::recent": "briefing",
                            "briefing::since": "briefing", "briefing::trail": "briefing"}.get(
                                target, aliases.get(target, target))
                    source = reader.split("/")[0] if reader.startswith("briefing/") else reader.replace("/", "::")
                    self.assertIn(f"module {source} now depends on {node}, a new ", failures[0])
                    self.ws.write(path, "")

    def assert_repository_edge_rejected(self, reader, *targets):
        from pathlib import Path

        ws = Workspace(self)
        policy = Path(HERE)
        ws.write(ratchets.NAMESPACES, (policy / "namespaces.tsv").read_text())
        namespaces = ratchets.load_namespaces(ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        source = "src/" + reader.replace("::", "/") + ".rs"
        baseline = policy / "baseline" / (source + ".tsv")
        if baseline.exists():
            ws.write(ratchets._baseline_path(ws.root, source), baseline.read_text())
        self.assertEqual(ws.check()[0], [])
        for target in targets:
            with self.subTest(reader=reader, target=target):
                ws.write(source, f"use crate::{target};\n")
                failures = ws.check()[0]
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"module {reader} now depends on {target}, a new ", failures[0])

    def test_moved_regions_modules_reject_unrelated_dependencies(self):
        self.assert_repository_edge_rejected("regions::breaks", "fs")

    def test_moved_ipc_modules_reject_unrelated_dependencies(self):
        for name in ("autostart", "client"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"ipc::{name}", "daemon")

    def test_moved_install_modules_reject_unrelated_dependencies(self):
        for name in ("binary_version", "guidance", "service", "user_install"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"install::{name}", "daemon")

    def test_moved_git_modules_reject_unrelated_dependencies(self):
        for name in ("observer", "remote", "sha1"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"git::{name}", "daemon")
        self.assert_repository_edge_rejected("git", "git::remote")

    def test_moved_person_modules_reject_unrelated_dependencies(self):
        for name in ("briefing_stats", "collisions", "count", "diagnostics", "git_trouble",
                     "notify", "report", "status_line", "today", "tokens"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"person::{name}", "daemon")

    def test_moved_cli_modules_reject_unrelated_dependencies(self):
        for name in ("demo", "skill"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"cli::{name}", "mcp")

    def test_definition_checks_cannot_import_the_daemon(self):
        self.assert_repository_edge_rejected("checks::definitions", "daemon")

    def test_moved_checks_modules_reject_unrelated_dependencies(self):
        self.assert_repository_edge_rejected("checks::test_output", "daemon", "checks::definitions")
        self.assert_repository_edge_rejected("checks::rewrite", "daemon", "checks::test_output")
        self.assert_repository_edge_rejected("checks::integrate", "daemon", "checks::definitions")
        self.assert_repository_edge_rejected("checks::landing", "daemon", "briefing")

    def test_only_the_ownership_worktree_calls_the_formatter_and_lines(self):
        self.assert_repository_edge_rejected("ownership", "ownership::formatter", "ownership::lines")

    def test_moved_ownership_modules_reject_unrelated_dependencies(self):
        for name in ("adopt", "formatter", "journal", "lines", "reformat"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"ownership::{name}", "daemon")

    def test_private_files_cannot_import_application_or_host_adapters(self):
        self.assert_repository_edge_rejected("fs", "ownership", "hook::codex")

    def test_settings_files_cannot_import_application_or_host_adapters(self):
        self.assert_repository_edge_rejected("fs::settings_file", "ownership", "hook::codex")

    def test_client_cannot_import_settings_files(self):
        self.assert_repository_edge_rejected("ipc::client", "fs::settings_file")

    def test_index_format_cannot_import_index_storage_or_other_adapters(self):
        self.assert_repository_edge_rejected("graph::index_file", "graph", "git", "ownership")

    def test_tokens_cannot_import_the_index_format(self):
        self.assert_repository_edge_rejected("person::tokens", "graph::index_file")

    def test_same_layer_access_to_a_feature_can_be_granted_separately(self):
        self.namespaces("namespace a infrastructure", "namespace b infrastructure",
                        "namespace c infrastructure", "role b::settings feature",
                        "allow a b::settings", "allow c b")
        self.ws.write("src/b/settings.rs", "")
        self.ws.write("src/a.rs", "use crate::b::settings;\n")
        self.ws.write("src/c.rs", "use crate::b;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a.rs", "use crate::b;\n")
        self.ws.write("src/c.rs", "use crate::b::settings;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("module a now depends on b, a new same-layer", failures[0])
        self.assertIn("module c now depends on b::settings, a new same-layer", failures[1])

    def test_moved_module_keeps_its_own_import_permissions(self):
        self.namespaces("namespace a application", "namespace b application",
                        "role a::x module", "role a::y module", "allow a::x b",
                        "allow b a", "only b a::x")
        self.ws.write("src/a/x.rs", "use crate::b;\n")
        self.ws.write("src/a/y.rs", "")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a/y.rs", "use crate::{a::x, b};\n")
        self.ws.write("src/a.rs", "use crate::b;\n")
        failures = "\n".join(self.failures())
        for reader, target, reason in [("a::y", "a::x", "same-layer"),
                                       ("a::y", "b", "only-list"), ("a", "b", "only-list")]:
            self.assertIn(f"module {reader} now depends on {target}, a new {reason}", failures)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/a/x.rs", "")
        self.ws.write("src/b.rs", "use crate::a::x;\n")
        self.assertIn("module b now depends on a::x, a new same-layer", "\n".join(self.failures()))

    def test_module_cannot_import_a_sibling_adapter(self):
        self.namespaces("namespace a -", "namespace b -", "role a::x module", "role a::host adapter")
        self.ws.write("src/a/host.rs", "")
        self.ws.write("src/a/x.rs", "use super::host;\n")
        self.assertIn("module a::x now depends on a::host, a new adapter", "\n".join(self.failures()))

    def test_module_import_requires_both_parent_and_module_only_lists(self):
        self.namespaces("namespace a -", "namespace b -", "namespace c -", "role b::x module",
                        "only b c", "only b::x a c")
        self.ws.write("src/b/x.rs", "")
        self.ws.write("src/c.rs", "use crate::b::x;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a.rs", "use crate::b::x;\n")
        self.assertIn("module a now depends on b::x, a new only-list (b is imported only from c)",
                      "\n".join(self.failures()))
        self.namespaces("namespace a -", "namespace b -", "namespace c -", "role b::x module",
                        "only b a c", "only b::x c")
        self.assertIn("module a now depends on b::x, a new only-list (b::x is imported only from c)",
                      "\n".join(self.failures()))

    def test_module_roles_preserve_hook_and_ownership_boundaries(self):
        for reader, target, boundary in [
            ("hook", "briefing::detail", "briefing"),
            ("hook", "recent::detail", "briefing"),
            ("hook", "adopt::detail", "ownership"),
            ("ownership::detail", "formatter", "ownership"),
            ("ownership", "formatter::detail", "ownership"),
            ("formatter", "ownership::detail", "ownership"),
        ]:
            with self.subTest(reader=reader, target=target):
                ws = Workspace(self)
                parents = [node.split("::")[0] for node in (reader, target)]
                module = reader if "::" in reader else target
                ws.write(ratchets.NAMESPACES, f"namespace {parents[0]} -\nnamespace {parents[1]} -\n"
                         f"role {module} module\n")
                for parent in parents:
                    ws.write(f"src/{parent}.rs", "")
                ws.write("src/" + target.replace("::", "/") + ".rs", "")
                ws.write("src/" + reader.replace("::", "/") + ".rs", f"use crate::{target};\n")
                failures, _ = ws.check()
                self.assertIn(f"module {reader} now depends on {target}, a new {boundary} boundary",
                              "\n".join(failures))

    def test_only_and_allow_from_require_module_roles(self):
        for role in ("adapter", "feature"):
            for row in ("allow a::x b", "only a::x b", "only b a a::x"):
                with self.subTest(role=role, row=row):
                    with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: .*a::x.*module"):
                        ratchets.parse_namespaces(f"namespace a -\nnamespace b -\n{row}\nrole a::x {role}",
                                                  "namespaces.tsv")

    def test_time_children_cannot_import_other_capabilities(self):
        from pathlib import Path

        policy = Path(HERE)
        self.ws.write(ratchets.NAMESPACES, (policy / "namespaces.tsv").read_text())
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        readers = ["time/clock", "time/local_day", "time/zone"]
        for reader in readers:
            source = f"src/{reader}.rs"
            self.ws.write(source, "")
            baseline = policy / "baseline" / (source + ".tsv")
            if baseline.exists():
                self.ws.write("scripts/ratchets/" + str(baseline.relative_to(policy)), baseline.read_text())
        self.ws.write("src/time.rs", (policy.parents[1] / "src/time.rs").read_text())
        self.assertEqual(self.failures(), [])
        for reader in readers:
            node = reader.replace("/", "::")
            owner = reader.split("/")[0]
            source = f"src/{reader}.rs"
            self.ws.write("src/person/today.rs", f"use crate::{node};\n")
            for target, reason in [
                ("person::today", "cycle"),
                ("briefing", "outward (utility -> application)"),
                ("person::report", "outward (utility -> application)"),
                ("fs", "outward (utility -> infrastructure)"),
                ("cli", "outward (utility -> interface)"),
                ("text", f"same-layer (utility, no `allow {owner} text` row)"),
            ]:
                with self.subTest(reader=reader, target=target):
                    self.ws.write(source, f"use crate::{target};\n")
                    self.assertIn(f"module {node} now depends on {target}, a new {reason} edge",
                                  "\n".join(self.failures()))
                    self.ws.write(source, "")

    def test_autostart_cannot_read_host_directories_from_service(self):
        self.assert_repository_edge_rejected("ipc::autostart", "install::service")

    def test_hook_install_cannot_use_user_installation(self):
        self.assert_repository_edge_rejected("install", "install::user_install")

    def test_hook_install_cannot_open_private_files_directly(self):
        self.assert_repository_edge_rejected("install", "fs")

    def test_mcp_cannot_call_the_cli_doctor(self):
        self.assert_repository_edge_rejected("mcp", "cli")

    def test_cli_task_skills_keeps_its_dependency_boundaries(self):
        self.assert_repository_edge_rejected("mcp", "cli::task_skills")
        self.assert_repository_edge_rejected("cli::task_skills", "daemon")
        self.assert_repository_edge_rejected("cli::task_skills", "cli")

    def test_store_cannot_read_request_ids_from_the_wait_hook(self):
        self.assert_repository_edge_rejected("store", "hook::wait")

    def test_hook_spool_and_wait_cannot_import_other_application_modules(self):
        for reader in ("hook::spool", "hook::wait"):
            self.assert_repository_edge_rejected(reader, "briefing")

    def test_hook_between_steps_and_watch_turn_keep_their_boundaries(self):
        self.assert_repository_edge_rejected("hook", "hook::between_steps")
        self.assert_repository_edge_rejected("hook::between_steps", "hook")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "hook::between_steps")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "briefing")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "mcp")
        self.assert_repository_edge_rejected("mcp", "hook::between_steps")
        self.assert_repository_edge_rejected("mcp", "hook::between_steps::watch_turn")

    def test_hook_can_read_only_its_permitted_module_children(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            rows = policy.read()
        self.ws.write(ratchets.NAMESPACES, rows + "\nrole hook::permitted module\n"
                      "role hook::private module\nallow hook hook::permitted\n")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        self.ws.write("src/hook.rs", "use crate::hook::permitted;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook.rs", "use crate::hook::private;\n")
        self.ws.write("src/mcp.rs", "use crate::hook::permitted;\n")
        failures = "\n".join(self.failures())
        self.assertIn("module hook now depends on hook::private, a new same-layer", failures)
        self.assertIn("module mcp now depends on hook::permitted, a new only-list", failures)

    def test_hook_calls_a_capability_operation_without_access_to_its_internals(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\thook\tapplication",
                        "namespace\townership\tapplication", "role\townership::worktree\tfeature",
                        "allow\thook\townership")
        self.ws.write("src/ownership.rs", "mod worktree;\nmod commit;\n")
        self.ws.write("src/ownership/worktree.rs", "")
        self.ws.write("src/ownership/commit.rs", "")
        self.ws.write("src/lib.rs", "pub use ownership::commit;\n")
        self.ws.write("tests/commit.rs", "use langspan::commit;\n")
        self.ws.write("src/hook.rs", "use crate::ownership::worktree::guard_commit;\n")
        self.assertEqual(self.failures(), [])
        for path in ("commit", "ownership::commit"):
            with self.subTest(path=path):
                self.ws.write("src/hook.rs", f"use crate::{path}::guard_hook;\n")
                self.assertIn("use ownership::worktree", "\n".join(self.failures()))

    def test_hook_adapters_keep_their_own_dependency_edges(self):
        self.namespaces("namespace\thook\tapplication", "namespace\ta\tutility", "namespace\tb\tutility",
                        "role\thook::x\tadapter", "role\thook::y\tadapter")
        self.ws.write("src/hook.rs", "mod x;\nmod y;\n")
        self.ws.write("src/a.rs", "")
        self.ws.write("src/hook/x.rs", 'fn f() { super::y::run("codex"); crate::a::run(); }')
        self.ws.write("src/hook/y.rs", "")
        failures = self.failures()
        self.assertEqual(len(failures), 2, failures)
        self.assertTrue(all("hook adapter" in failure for failure in failures))

    def test_hook_adapter_resolves_workspace_without_installer_access(self):
        self.namespaces("namespace\thook\tapplication", "namespace\thook_workspace\tapplication",
                        "namespace\tinstall\tinfrastructure", "namespace\ta\tutility",
                        "namespace\tb\tutility", "role\thook::x\tadapter",
                        "allow\thook\thook_workspace")
        self.ws.write("src/hook.rs", "mod x;\n")
        self.ws.write("src/hook_workspace.rs", "")
        self.ws.write("src/install.rs", "")
        self.ws.write("src/hook/x.rs", "use crate::hook_workspace::resolve_workspace;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook/x.rs", "use crate::install::read;\n")
        self.assertIn("hook adapter", self.failures()[0])

    def test_hook_adapter_cannot_parse_patch_sections(self):
        self.namespaces("namespace\thook\tapplication", "namespace\ta\tutility", "namespace\tb\tutility",
                        "role\thook::x\tadapter")
        self.ws.write("src/hook.rs", "mod x;\n")
        self.ws.write("src/hook/x.rs", "mod nested;\n")
        path = "src/hook/x/nested.rs"
        parser = 'fn added(line: &str) -> Option<&str> { line.strip_prefix(r#"*** Add File: "#) }\n'
        self.ws.write(path, "#[cfg(test)]\n" + parser)
        self.assertEqual(self.failures(), [])
        self.ws.write(path, parser)
        self.assertEqual(self.failures(), [f"{path}:1: parse patch text through crate::regions::patch"])

    def test_a_malformed_namespaces_row_names_the_line(self):
        for row, what in [("namespace\ta\tdomain", "unknown layer 'domain'"),
                          ("role\tb::x\tport", "unknown role 'port'"),
                          ("allow\tb\tnope", "nope is not a namespace"),
                          ("allow\tb\tb::missing", "b::missing has no role"),
                          ("namespace\ta", "expected `namespace NAME LAYER`")]:
            self.namespaces("namespace\tb\t-", row)
            with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: .*" + re.escape(what)):
                self.ws.check()


class RestrictedApis(unittest.TestCase):
    table = "scripts/ratchets/restricted-apis.tsv"

    def test_shared_hooks_get_host_identity_from_the_catalog(self):
        ws = Workspace(self)
        ws.write("src/hook.rs", "mod lifecycle;\n")
        for path in ("src/hook.rs", "src/hook/lifecycle.rs"):
            for identity in ('"claude-code"', 'r#"codex"#', '"codex."', 'Vendor::Cursor',
                             'crate::hosts::HERMES_SOURCE', 'crate::codex::SOURCE'):
                with self.subTest(path=path, identity=identity):
                    ws.write(path, f"fn check() {{ let _ = {identity}; }}\n")
                    failures, _ = ws.check()
                    self.assertEqual(len(failures), 1, failures)
                    self.assertIn(path, failures[0])
                    self.assertIn("host catalog", failures[0])
            ws.write(path, 'use std::io::Cursor;\n#[cfg(test)]\nmod tests { fn check() { let _ = "cursor"; } }\n')
            self.assertEqual(ws.check()[0], [])

    def check_api(self, api, call, abstraction, fix, *, hard_ban=False):
        ws = Workspace(self)
        path = "crates/core/src/new.rs"
        source = f"fn run() {{\n    {call};\n}}\n"
        for module in ("process", "graph", "hook"):
            ws.write(f"src/{module}.rs", "")
        ws.write(abstraction, source)
        ws.write(path, source)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn(f"{path}:2", failures[0])
        self.assertIn(fix, failures[0])
        ws.write(self.table, f"{api}\t{path}\t1\n")
        if hard_ban:
            with self.assertRaisesRegex(ratchets.RatchetError, f"{api} does not allow a baseline"):
                ws.check()
            return
        self.assertEqual(ws.check(), ([], []))
        ws.write(path, "")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn(f"{self.table}:1", failures[0])
        self.assertIn(path, failures[0])
        self.assertIn("0", failures[0])
        ws.remove(path)
        self.assertEqual(ws.check()[0], failures)
        ws.write(self.table, "")
        self.assertEqual(ws.check(), ([], []))

    def test_git(self):
        self.check_api("git", 'std::process::Command::new(\n        /* program */ r#"git"#,\n    )',
                       "src/git.rs", "crate::git", hard_ban=True)

    def test_process(self):
        self.check_api("process", 'Command::new("git-lfs")',
                       "src/process/bounded.rs", "crate::process::bounded")

    def test_dispatch_group_launch_belongs_to_the_process_adapter(self):
        ws = Workspace(self)
        host = "src/dispatch/host.rs"
        ws.write("src/dispatch.rs", "mod host;\n")
        ws.write("src/process.rs", "mod group;\n")
        call = "fn launch() { Command::new(agent); }\n"
        ws.write("src/process/group.rs", call)
        ws.write(host, call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{host}:1", failures[0])
        self.assertIn("crate::process::group", failures[0])

    def test_dashboard_handoff_belongs_to_the_terminal_adapter(self):
        ws = Workspace(self)
        wizard = "src/cli/setup/dashboard_offer.rs"
        adapter = "src/process/terminal.rs"
        ws.write("src/cli/mod.rs", "mod setup;\n")
        ws.write("src/cli/setup.rs", "mod dashboard_offer;\n")
        ws.write("src/process.rs", "mod terminal;\n")
        call = "fn launch() { Command::new(std::env::current_exe()?); }\n"
        ws.write(adapter, call)
        ws.write(wizard, call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{wizard}:1", failures[0])
        self.assertIn("crate::process::terminal::open_dashboard", failures[0])

    def test_sql(self):
        for call, owner in [('db.prepare(sql)', "src/graph/query.rs"),
                            ('db.execute(sql, params![x, y])', "src/store.rs"),
                            ('rusqlite::Connection::open(path)', "src/hook/hermes/state.rs")]:
            with self.subTest(call=call):
                self.check_api("sql", call, owner, "crate::store", hard_ban=True)

    def test_the_index_format_cannot_open_a_database(self):
        ws = Workspace(self)
        path = "src/graph/index_file.rs"
        ws.write("src/graph.rs", "mod index_file;\n")
        ws.write(path, "fn open() { rusqlite::Connection::open(path); }\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{path}:1: direct sql outside its owner", failures[0])

    def test_sleep(self):
        for call in ["std::thread::sleep(delay)", "tokio::time::sleep(delay).await"]:
            with self.subTest(call=call):
                self.check_api("sleep", call, "src/process/bounded.rs", "caller-owned deadline")

    def test_only_the_windows_pipe_deadline_owner_can_wait_for_a_busy_pipe(self):
        ws = Workspace(self)
        root = "crates/langspan-windows"
        ws.write(f"{root}/Cargo.toml", '[package]\nname = "langspan-windows"\n')
        ws.write(f"{root}/src/lib.rs", "mod pipe_client;\n")
        call = "async fn retry() { tokio::time::sleep(delay).await; }\n"
        ws.write(f"{root}/src/pipe_client.rs", "mod deadline;\n" + call)
        ws.write(f"{root}/src/pipe_client/deadline.rs", call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{root}/src/pipe_client.rs:2", failures[0])
        self.assertIn("caller-owned deadline", failures[0])

    def test_only_the_setup_frame_pacer_can_sleep_for_a_blink(self):
        ws = Workspace(self)
        ws.write("src/cli/mod.rs", "mod setup;\n")
        ws.write("src/cli/setup.rs", "mod brand;\nmod pace;\n")
        call = "fn hold_frame() { std::thread::sleep(duration); }\n"
        ws.write("src/cli/setup/pace.rs", call)
        ws.write("src/cli/setup/brand.rs", call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/cli/setup/brand.rs:1", failures[0])
        self.assertIn("pace::hold_frame", failures[0])

    def test_test_code_strings_comments_and_store_operations_do_not_count(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn run() {\n    let s = r#"Command::new("git") db.prepare(sql)"#;\n'
                 '    /* tokio::time::sleep(delay) */\n    store.execute(id, cmd, prepared, now);\n}\n'
                 '#[cfg(test)]\nmod tests { fn check() { Command::new("sh"); } }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_test_modules_with_child_files_or_a_path_attribute_are_excluded(self):
        ws = Workspace(self)
        ws.write("src/a.rs", '#[cfg(test)]\nmod tests { mod child; }\n'
                 '#[cfg(test)]\n#[path = "elsewhere.rs"]\nmod separate;\n')
        for path in ("src/a/tests/child.rs", "src/elsewhere.rs"):
            ws.write(path, 'fn helper() { Command::new("git"); }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_imported_names_still_identify_the_api(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'use std::process::Command as Process;\n'
                 'use tokio::time::sleep as pause;\n'
                 'fn run() { Process::new("git"); pause(delay); }\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 2)
        self.assertTrue(any("crate::git" in msg for msg in failures))
        self.assertTrue(any("caller-owned deadline" in msg for msg in failures))

    def test_a_nested_test_module_does_not_exempt_a_production_sibling(self):
        ws = Workspace(self)
        root = "crates/core/src"
        ws.write(f"{root}/lib.rs", "mod helpers;\nmod inner {\n#[cfg(test)]\nmod helpers { mod child; }\n}\n")
        ws.write(f"{root}/helpers.rs", "mod child;\n")
        for path in ("inner/helpers/child.rs", "helpers/child.rs"):
            ws.write(f"{root}/{path}", 'fn helper() { Command::new("git"); }\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn(f"{root}/helpers/child.rs:1", failures[0])


class StringErrors(unittest.TestCase):
    SOURCE = (
        "fn one() -> Result<(), String> { Ok(()) }\n"
        "fn two() -> Result<Vec<(u8, u8)>, String> { Ok(Vec::new()) }\n"
        "fn three(f: impl Fn() -> u8) -> Result<Box<dyn Fn() -> u8>, String> { todo() }\n"
        "fn four() {\n    let ask = |x: u8| -> Result<u8, String> { Ok(x) };\n}\n"
        "fn other() -> Result<String, Error> { todo() }\n"
        "fn io() -> io::Result<String> { todo() }\n"
        "// fn comment() -> Result<(), String>\n"
        "#[cfg(test)]\nmod tests {\n    fn test() -> Result<(), String> { Ok(()) }\n}\n"
    )

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", self.SOURCE)
        self.ws.write("src/b.rs", "")
        self.ws.write(ratchets.STRING_ERRORS, "langspan\t4\n")

    def test_the_fixture_counts_production_signatures_only(self):
        self.assertEqual(ratchets.Source(self.SOURCE).string_errors(), 4)
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_new_string_error_fails_for_its_crate(self):
        self.ws.write("src/b.rs", "fn five() -> Result<u8, String> { Ok(0) }\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crate langspan: 5 `Result<_, String>` signatures, baseline 4", failures[0])
        self.assertIn("src/b.rs 1", failures[0])

    def test_a_crate_without_a_row_allows_none(self):
        self.ws.write("crates/core/src/lib.rs", "fn five() -> Result<u8, String> { Ok(0) }\n")
        failures, _ = self.ws.check()
        self.assertIn("crate core: 1 `Result<_, String>` signatures, baseline 0", failures[0])

    def test_fewer_string_errors_names_the_row_to_lower(self):
        self.ws.write("src/a.rs", "fn one() -> Result<(), String> { Ok(()) }\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1)
        self.assertIn("crate langspan: 1 `Result<_, String>` signatures, baseline 4", improvements[0])
        self.assertIn(f"set its row in {ratchets.STRING_ERRORS} to 1", improvements[0])

    def test_a_malformed_row_names_the_line(self):
        self.ws.write(ratchets.STRING_ERRORS, "langspan 4\n")
        with self.assertRaisesRegex(ratchets.RatchetError, "string-errors.tsv:1: expected"):
            self.ws.check()


class StrIds(unittest.TestCase):
    SOURCE = (
        "pub(crate) fn one(workspace_id: &str) {}\n"
        "fn two<'a>(state: &State, session_id: &'a str) -> &'a str { todo() }\n"
        "fn three(\n    workspace_id: &str,\n    session_id: &str,\n    f: impl Fn(u8) -> u8,\n) {}\n"
        "fn typed(workspace_id: &WorkspaceId, session_id: Option<&str>) {}\n"
        "fn other(peer_session_id: &str, path: &str) {}\n"
        "// fn comment(session_id: &str) {}\n"
        "#[cfg(test)]\nmod tests {\n    fn test(session_id: &str) {}\n}\n"
    )

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("crates/core/src/lib.rs", self.SOURCE)
        self.ws.write("src/a.rs", "fn unmeasured(session_id: &str) {}\n")
        self.ws.write("src/b.rs", "")
        self.ws.write(ratchets.STR_IDS, "core\t3\n")

    def test_the_fixture_counts_production_signatures_once_each(self):
        self.assertEqual(ratchets.Source(self.SOURCE).str_ids(), 3)
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_new_str_id_parameter_fails_for_its_crate(self):
        self.ws.write("crates/core/src/lib.rs", self.SOURCE + "fn four(session_id: &str) {}\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("crate core: 4 signatures with a `&str` ID parameter, baseline 3", failures[0])
        self.assertIn("crates/core/src/lib.rs 4", failures[0])
        self.assertIn("&WorkspaceId or &SessionId", failures[0])

    def test_a_crate_without_a_row_is_not_measured(self):
        self.ws.write("src/b.rs", "fn more(workspace_id: &str) {}\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_fewer_str_ids_names_the_row_to_lower(self):
        self.ws.write("crates/core/src/lib.rs", "fn one(workspace_id: &str) {}\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1)
        self.assertIn("crate core: 1 signatures with a `&str` ID parameter, baseline 3", improvements[0])
        self.assertIn(f"set its row in {ratchets.STR_IDS} to 1", improvements[0])

    def test_a_malformed_row_names_the_line(self):
        self.ws.write(ratchets.STR_IDS, "core 3\n")
        with self.assertRaisesRegex(ratchets.RatchetError, "str-ids.tsv:1: expected"):
            self.ws.check()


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


def git(root, *args):
    subprocess.run(
        ["git", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false",
         "-c", "user.name=t", "-c", "user.email=t@example.com", *args],
        cwd=root, check=True, capture_output=True,
    )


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
        original = ratchets.SPLICE_MARKERS
        ratchets.SPLICE_MARKERS = original | {"view2"}
        try:
            self.assertEqual(self.counted("a.html", page), [(3, "html")])
        finally:
            ratchets.SPLICE_MARKERS = original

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


class LibAliases(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "pub(crate) mod inner;\n")
        self.ws.write("src/b/inner.rs", "")

    def test_new_pub_or_private_alias_in_lib_rs_fails(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nuse b::inner;\n")
        self.ws.write("src/a.rs", "use crate::inner;\n")
        self.assertEqual(self.ws.check(), ([], []))

        self.ws.write("src/lib.rs", "mod a;\nmod b;\nuse b::inner;\npub use b::inner as extra;\n")
        self.ws.write("src/a.rs", "use crate::{extra, inner};\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/lib.rs:4:", failures[0])
        self.assertIn("import the real path crate::<owner>::<module>; lib.rs re-exports no compatibility aliases", failures[0])

    def test_widening_allowlisted_alias_to_pub_use_fails(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\npub use b::inner;\n")
        self.ws.write("src/a.rs", "use crate::inner;\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("compatibility alias `pub use b::inner;` is disallowed", failures[0])
        self.assertIn("allowlisted alias `use b::inner;` is no longer in src/lib.rs", failures[1])

    def test_allowlist_is_shrink_only_and_rejects_pub_rows(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("remove its row from the shrink-only allowlist", failures[0])

        self.ws.write(ratchets.LIB_ALIASES, "pub use b::inner;\tsrc/frozen.rs\n")
        with self.assertRaises(ratchets.RatchetError):
            self.ws.check()


class TestExecutableWrites(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)

    def test_fs_write_followed_by_executable_permissions_fails(self):
        self.ws.write(
            "tests/fake.rs",
            'fn f(p: &Path) {\n'
            '    fs::write(&p, "#!/bin/sh\\n").unwrap();\n'
            '    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();\n'
            '}\n',
        )
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 2, failures)
        self.assertEqual(
            failures[0],
            "tests/fake.rs:2: writes a fixture executable with fs::write, "
            "which follows a symlink to the real tool; use support::write_executable(path, body)",
        )
        self.assertIn("tests/fake.rs:3: makes a file executable by hand", failures[1])

    def test_file_create_with_method_set_permissions_fails(self):
        self.ws.write(
            "tests/fake.rs",
            'fn f(p: &Path) {\n'
            '    let mut file = File::create(&p).unwrap();\n'
            '    file.write_all(b"#!/bin/sh\\n").unwrap();\n'
            '    file.set_permissions(fs::Permissions::from_mode(0o700)).unwrap();\n'
            '}\n',
        )
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("tests/fake.rs:2: writes a fixture executable with File::create", failures[0])

    def test_fs_write_to_bin_or_tools_path_literal_fails(self):
        self.ws.write(
            "tests/fake.rs",
            'fn f(base: &Path) {\n'
            '    fs::write(base.join("bin/tmux"), "#!/bin/sh\\n").unwrap();\n'
            '    fs::write(base.join("tools/git"), "#!/bin/sh\\n").unwrap();\n'
            '}\n',
        )
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("tests/fake.rs:2:", failures[0])
        self.assertIn("tests/fake.rs:3:", failures[1])

    def test_helper_and_unrelated_writes_pass(self):
        self.ws.write(
            "tests/support/mod.rs",
            'pub fn h(p: &Path) {\n'
            '    fs::write(p.join("bin/tool"), "x").unwrap();\n'
            '    fs::set_permissions(p.join("bin/tool"), fs::Permissions::from_mode(0o755)).unwrap();\n'
            '}\n',
        )
        self.ws.write(
            "tests/ok.rs",
            'fn f(base: &Path, state: &Path) {\n'
            '    support::write_executable(base.join("bin/tmux"), "#!/bin/sh\\n");\n'
            '    fs::write(base.join("work/src/api.rs"), "#!/bin/sh\\n").unwrap();\n'
            '    fs::create_dir(state).unwrap();\n'
            '    fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();\n'
            '}\n',
        )
        self.assertEqual(self.ws.check()[0], [])

    def test_bin_write_allowlist_is_shrink_only(self):
        self.ws.write(ratchets.TEST_BIN_WRITES, "tests/data.rs\t1\n")
        self.ws.write(
            "tests/data.rs",
            'fn f(base: &Path) {\n'
            '    fs::write(base.join("bin/open.json"), "{}").unwrap();\n'
            '}\n',
        )
        self.assertEqual(self.ws.check()[0], [])

        self.ws.write(
            "tests/data.rs",
            'fn f(base: &Path) {\n'
            '    fs::write(base.join("bin/open.json"), "{}").unwrap();\n'
            '    fs::write(base.join("bin/tmux"), "#!/bin/sh\\n").unwrap();\n'
            '}\n',
        )
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("tests/data.rs:3:", failures[1])

        self.ws.write("tests/data.rs", "fn f() {}\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("remove the row", failures[0])


    def test_hand_made_executable_modes_need_the_prewarm_helper_and_shrink_only(self):
        self.ws.write(
            "tests/support/mod.rs",
            'pub fn h(p: &Path) {\n'
            '    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();\n'
            '}\n',
        )
        self.ws.write(
            "tests/ok.rs",
            'fn f(base: &Path, state: &Path) {\n'
            '    support::write_prewarmed_executable(base.join("bin/tmux"), "#!/bin/sh\\n");\n'
            '    fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();\n'
            '    assert_eq!(fs::metadata(state).unwrap().permissions().mode() & 0o777, 0o755);\n'
            '    // chmod +x in a comment\n'
            '}\n',
        )
        self.assertEqual(self.ws.check()[0], [])

        self.ws.write(
            "tests/raw.rs",
            'fn f(p: &Path, o: &mut OpenOptions) {\n'
            '    fs::set_permissions(\n'
            '        p,\n'
            '        fs::Permissions::from_mode(0o755),\n'
            '    ).unwrap();\n'
            '    o.mode(0o711);\n'
            '    let script = "chmod +x \\"$1\\"; chmod 0755 b; chmod 700 c";\n'
            '}\n',
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            [f.split(":")[1] for f in failures], ["2", "6", "7", "7"], failures
        )
        self.assertIn("support::write_prewarmed_executable(path, body)", failures[0])

        self.ws.write(ratchets.TEST_EXEC_MODES, "tests/raw.rs\t4\n")
        self.assertEqual(self.ws.check()[0], [])

        self.ws.write("tests/raw.rs", "fn f() {}\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{ratchets.TEST_EXEC_MODES}: tests/raw.rs has 0 hand-made executables, allowlist 4; remove the row", failures[0])

    def test_test_bin_writes_table_keeps_only_existing_test_paths_for_base_gate(self):
        repo = os.path.abspath(os.path.join(HERE, "..", ".."))
        self.assertNotEqual(ratchets.TEST_BIN_WRITES, ratchets.TEST_EXEC_MODES)
        for table in (ratchets.TEST_BIN_WRITES, ratchets.TEST_EXEC_MODES):
            rows = ratchets.load_crate_rows(repo, table)
            for path in rows:
                self.assertTrue(
                    os.path.isfile(os.path.join(repo, path)),
                    f"{table} row {path!r} must name a real test file so "
                    "origin/trunk's land-gate ratchets.py accepts it",
                )
        self.assertEqual(ratchets.test_executable_write_failures(repo), [])
        self.assertEqual(ratchets.test_raw_exec_mode_failures(repo), [])


class WallClockRatchet(unittest.TestCase):
    def test_system_time_now_banned_outside_owner_and_shrink_only(self):
        ws = Workspace(self)
        ws.write("src/store.rs", "fn wall() { let _ = std::time::SystemTime::now(); }\n")
        ws.write("src/a.rs", "fn deadline() {\n    let _ = SystemTime::now();\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("crate::time::clock::now_ms", failures[0])
        ws.write(ratchets.WALL_CLOCK, "src/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", "#[cfg(test)]\nmod tests { fn t() { let _ = SystemTime::now(); } }\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("remove the row", failures[0])


class StdoutRatchet(unittest.TestCase):
    def test_stdout_banned_outside_cli_while_eprintln_allowed(self):
        ws = Workspace(self)
        ws.write("src/cli.rs", "mod render;\n")
        ws.write("src/cli/render.rs", 'fn ok() { println!("json"); }\n')
        ws.write("src/a.rs", 'fn log() {\n    eprintln!("stderr");\n    println!("oops");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        self.assertIn("log_json", failures[0])
        ws.write(ratchets.STDOUT_ALLOWLIST, "src/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", 'fn log() { eprintln!("stderr"); }\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("remove the row", failures[0])


class StderrJsonRatchet(unittest.TestCase):
    def test_eprintln_of_a_json_value_is_banned_in_every_crate(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn log() {\n    eprintln!("{}", json!({"level": "warn"}));\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("log_json", failures[0])
        planted = {
            "src/a.rs": 'fn log(v: &Value) {\n    eprintln!(\n        "{}",\n        serde_json::json!({"event": "x"})\n    );\n}\n',
            "src/b.rs": 'fn log(v: &Value) {\n    eprint!("{}\\n", serde_json::to_string(v).unwrap());\n}\n',
            "crates/core/src/lib.rs": 'fn log() {\n    writeln!(std::io::stderr(), "{}", json!({"a": 1})).ok();\n}\n',
            "src/c.rs": 'fn log(e: E) {\n    eprintln!("{}: {}", e.kind(), json!({"a": 1}));\n}\n',
        }
        for path, text in planted.items():
            with self.subTest(path=path):
                ws = Workspace(self)
                ws.write(path, text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"{path}:2", failures[0])
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn f(r: R) {\n    match r {\n        Err(e) => eprintln!("could not send: {e}"),\n'
                 '        Ok(v) => send(json!({"v": v})),\n    }\n}\n'
                 '#[cfg(test)]\nmod tests { fn t() { eprintln!("{}", json!({})); } }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_json_reaching_stderr_another_way_is_banned_in_a_file_without_the_helper(self):
        planted = {
            "binding": ('fn log() {\n    let line = json!({"level": "info"});\n    eprintln!("{line}");\n}\n', 3),
            "match binding": ('fn log(r: R) {\n    let line = match r {\n        Ok(_) => serde_json::json!({"a": 1}),\n'
                              '        Err(_) => serde_json::json!({"b": 2}),\n    };\n    eprintln!("{}", line);\n}\n', 6),
            "typed parameter": ('fn log(value: serde_json::Value) {\n    eprintln!("{value}");\n}\n', 2),
            "raw literal": ('fn log() {\n    eprintln!(r#"{{"level":"error","event":"x"}}"#);\n}\n', 2),
            "escaped literal": ('fn log() {\n    eprint!("{{\\"level\\":\\"warn\\"}}\\n");\n}\n', 2),
            "stderr binding": ('fn log() {\n    let mut e = std::io::stderr();\n    writeln!(e, "{}", json!({"a": 1})).ok();\n}\n', 3),
            "locked binding": ('fn log() {\n    let mut err = io::stderr().lock();\n'
                               '    let _ = write!(err, "{}\\n", serde_json::json!({"a": 1}));\n}\n', 3),
            "write_all": ('fn log(v: &V) -> R {\n    std::io::stderr().write_all(serde_json::to_string(v)?.as_bytes())?;\n'
                          '    Ok(())\n}\n', 2),
            "write_all on a binding": ('fn log(v: &V) -> R {\n    let mut out = stderr().lock();\n'
                                       '    out.write_all(&serde_json::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "imported to_string": ('use serde_json::to_string;\nfn log(v: &V) -> R {\n    eprintln!("{}", to_string(v)?);\n'
                                   '    Ok(())\n}\n', 3),
            "nested parentheses": ('fn log(a: A) {\n    eprintln!("{} {}", f(g(h(1))), wrap(inner(json!({"a": 1}))));\n}\n', 2),
        }
        for name, (text, line) in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"src/a.rs:{line}:", failures[0])
                self.assertIn("log_json", failures[0])
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn parse(s: &str) -> R {\n    match serde_json::from_str::<V>(s) {\n'
                 '        Err(error) => eprintln!("could not parse: {error}"),\n        Ok(_) => {}\n    }\n'
                 '    let error: serde_json::Error = make();\n    eprintln!("{error}");\n'
                 '    eprintln!("{}", serde_json::from_str::<V>(s).unwrap_err());\n'
                 '    std::io::stderr().write_all(format!("{s} ").as_bytes())?;\n'
                 '    let record = json!({"a": 1});\n    send(record);\n    eprintln!("sent {}", s);\n    Ok(())\n}\n')
        self.assertEqual(ws.check(), ([], []))

    def assert_each_flagged(self, planted):
        for name, (text, line) in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"src/a.rs:{line}:", failures[0])
                self.assertIn("log_json", failures[0])

    def assert_none_flagged(self, planted):
        for name, text in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                self.assertEqual(ws.check(), ([], []))

    def test_a_fully_qualified_write_to_a_stderr_handle_is_banned(self):
        self.assert_each_flagged({
            "std::io::Write::write_all": (
                'fn log(v: &V) -> R {\n'
                '    std::io::Write::write_all(&mut std::io::stderr(), serde_json::to_string(v)?.as_bytes())?;\n'
                '    Ok(())\n}\n', 2),
            "Write::write_all on a handle": (
                'fn log(v: &V) -> R {\n    let mut handle = std::io::stderr().lock();\n'
                '    Write::write_all(&mut handle, &serde_json::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "io::Write::write_all on a lock": (
                'fn log() {\n    let _ = io::Write::write_all(\n        &mut io::stderr().lock(),\n'
                '        json!({"a": 1}).to_string().as_bytes(),\n    );\n}\n', 2),
        })
        self.assert_none_flagged({
            "plain text, as in src/cli/hook.rs": (
                'fn wake(watched: W) {\n    let _ = std::io::Write::write_all(\n'
                '        &mut std::io::stderr().lock(),\n        watched.stderr.as_bytes(),\n    );\n}\n'),
            "JSON to a file": (
                'fn save(p: &P, v: &V) -> R {\n    let mut file = File::create(p)?;\n'
                '    Write::write_all(&mut file, &serde_json::to_vec(v)?)?;\n    Ok(())\n}\n'),
        })

    def test_renamed_and_glob_imports_and_two_step_bindings_are_caught(self):
        self.assert_each_flagged({
            "renamed import": (
                'use serde_json::to_string as ser;\nfn log(v: &V) -> R {\n    eprintln!("{}", ser(v)?);\n'
                '    Ok(())\n}\n', 3),
            "renamed in a group": (
                'use serde_json::{to_vec as bytes, Value};\nfn log(v: &V) -> R {\n'
                '    std::io::stderr().write_all(&bytes(v)?)?;\n    Ok(())\n}\n', 3),
            "glob import": (
                'use serde_json::*;\nfn log(v: &V) -> R {\n    eprintln!("{}", to_string(v)?);\n    Ok(())\n}\n', 3),
            "glob-imported Value": ('use serde_json::*;\nfn log(v: Value) {\n    eprintln!("{v}");\n}\n', 3),
            "two-step binding": (
                'fn log() {\n    let v = json!({"a": 1});\n    let s = v.to_string();\n    eprintln!("{s}");\n}\n', 4),
            "two-step binding through format!": (
                'fn log() {\n    let v = json!({"a": 1});\n    let s = format!("{v}");\n'
                '    eprintln!("{}", s);\n}\n', 4),
        })
        self.assert_none_flagged({
            "renamed import from another crate": (
                'use crate::text::to_string as ser;\nfn log(v: &V) {\n    eprintln!("{}", ser(v));\n}\n'),
            "renamed serde_json parser": (
                'use serde_json::from_str as parse;\nfn log(s: &str) {\n'
                '    eprintln!("{:?}", parse::<V>(s).err());\n}\n'),
            "a number read from a JSON value": (
                'fn log() {\n    let v = json!({"a": 1});\n    let n = v.as_object().map(|o| o.len());\n'
                '    eprintln!("{n:?}");\n}\n'),
        })

    def test_a_crate_or_module_alias_of_serde_json_is_followed(self):
        self.assert_each_flagged({
            "use serde_json as sj, sj::to_string": (
                'use serde_json as sj;\nfn log(v: &V) -> R {\n    eprintln!("{}", sj::to_string(v)?);\n'
                '    Ok(())\n}\n', 3),
            "use serde_json as sj, &sj::Value": (
                'use serde_json as sj;\nfn log(v: &sj::Value) {\n    eprintln!("{v}");\n}\n', 3),
            "use serde_json::{self as sj}": (
                'use serde_json::{self as sj};\nfn log(v: &V) -> R {\n'
                '    std::io::stderr().write_all(&sj::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "use serde_json::value, value::Value": (
                'use serde_json::value;\nfn log(v: value::Value) {\n    eprintln!("{v}");\n}\n', 3),
            "use serde_json::value, value::to_value": (
                'use serde_json::value;\nfn log(v: &V) -> R {\n    eprintln!("{}", value::to_value(v)?);\n'
                '    Ok(())\n}\n', 3),
        })
        self.assert_none_flagged({
            "use toml as sj": (
                'use toml as sj;\nfn log(v: &V) -> R {\n    eprintln!("{}", sj::to_string(v)?);\n    Ok(())\n}\n'),
        })

    def test_json_names_are_scoped_to_their_function_and_value_to_serde_json(self):
        self.assert_none_flagged({
            "a name reused in another function": (
                'fn a() {\n    let value = json!({"a": 1});\n    send(value);\n}\n'
                'fn b(value: &str) {\n    eprintln!("{}", value);\n}\n'),
            "Value from another crate beside a renamed serde_json Value": (
                'use serde_json::{to_vec, Value as Json};\nuse toml::Value;\n'
                'fn f(value: Value) {\n    eprintln!("{value}");\n}\n'),
            "Value from another crate in another module": (
                'mod a {\n    use serde_json::Value;\n    fn f(v: Value) -> V {\n        v\n    }\n}\n'
                'mod b {\n    use toml::Value;\n    fn g(value: Value) {\n        eprintln!("{value}");\n    }\n}\n'),
        })
        self.assert_each_flagged({
            "a renamed serde_json Value": (
                'use serde_json::{to_vec, Value as Json};\nfn f(value: Json) {\n    eprintln!("{value}");\n}\n', 3),
            "serde_json Value in this module": (
                'mod a {\n    use toml::Value;\n    fn f(v: Value) -> V {\n        v\n    }\n}\n'
                'mod b {\n    use serde_json::Value;\n    fn g(value: Value) {\n        eprintln!("{value}");\n    }\n}\n',
                10),
            "a binding in the same function": (
                'fn a(value: &str) {\n    send(value);\n}\n'
                'fn b() {\n    let value = json!({"a": 1});\n    eprintln!("{}", value);\n}\n', 6),
            "a serde_json Value field": (
                'struct S {\n    line: serde_json::Value,\n}\nimpl S {\n    fn log(&self) {\n'
                '        eprintln!("{}", self.line);\n    }\n}\n', 6),
        })

    def test_raw_eprintln_is_banned_in_a_file_that_logs_json_through_the_helper(self):
        ws = Workspace(self)
        ws.write("src/b.rs", 'fn ask() {\n    eprintln!("Enter y to apply.");\n}\n')
        ws.write("src/a.rs", 'fn log(line: Value) {\n    log_json(&json!({"event": "x"}));\n'
                 '    eprintln!("{line}");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        self.assertIn("log_text", failures[0])
        ws.write("src/a.rs", 'fn log(out: &mut W) {\n    write_json_line(out, &json!({"event": "x"}));\n'
                 '    eprint!("plain");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        ws.write("src/a.rs", 'fn log(line: Value) {\n    log_json(&json!({"event": "x"}));\n'
                 '    log_text("for a person");\n}\n')
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", 'fn log() {\n    crate::log_line(&json!({"event": "x"}));\n'
                 '    eprintln!("for a person");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])


class NetworkRatchet(unittest.TestCase):
    def test_network_sockets_banned_outside_documented_loopback_servers(self):
        ws = Workspace(self)
        ws.write("src/dashboard.rs", "fn serve() { let _ = TcpListener::bind(addr); }\n")
        ws.write("src/daemon.rs", "mod websocket;\n")
        ws.write("src/daemon/websocket.rs", "fn serve() { let _ = TcpListener::bind(addr); }\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", "fn bad() {\n    let _ = UdpSocket::bind(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("no telemetry or undocumented network calls", failures[0])
        ws.write("src/a.rs", "fn bad() {\n    let _ = TcpListener::bind(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("documented loopback servers", failures[0])
        ws.write("src/a.rs", "")
        ws.write("src/dashboard.rs", "fn leak() {\n    let _ = TcpStream::connect(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/dashboard.rs:2", failures[0])
class SrcTopLevelRatchet(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "")
        self.ws.write(
            ratchets.NAMESPACES,
            "namespace\ta\tutility\nnamespace\tb\tutility\n",
        )
        self.ws.write(
            ratchets.ARCHITECTURE,
            "# Architecture\n\n### Module map\n\n"
            "| Layer | Namespace | Holds |\n| --- | --- | --- |\n"
            "| utility | `a` | `a` |\n| | `b` | `b` |\n| | `c` | `c` |\n",
        )
        self.ws.write(
            ratchets.SRC_TOP_LEVEL,
            "src_top_level_modules\t2\nnamespace_rows\t2\n",
        )

    def test_matching_ceiling_passes(self):
        self.assertEqual(self.ws.check(), ([], []))

    def test_adding_a_top_level_module_fails_even_with_namespace_and_map_entries(self):
        self.ws.write("src/c.rs", "")
        self.ws.write(
            ratchets.NAMESPACES,
            "namespace\ta\tutility\nnamespace\tb\tutility\nnamespace\tc\tutility\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "src/ has 3 top-level modules, 2 allowed; put the new module under its owning "
                "namespace (docs/architecture.md), don't add a top-level one",
                "scripts/ratchets/namespaces.tsv: 3 namespace rows, 2 allowed; put the new module "
                "under its owning namespace (docs/architecture.md), don't add a top-level one",
            ],
        )

    def test_shrinking_below_ceiling_fails_and_asks_to_lower_it(self):
        self.ws.remove("src/b.rs")
        self.ws.write("src/lib.rs", "mod a;\n")
        self.ws.write(ratchets.NAMESPACES, "namespace\ta\tutility\n")
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/ratchets/src-top-level.tsv: src/ has 1 top-level modules, fewer than "
                "the 2 allowed; lower src_top_level_modules to 1",
                "scripts/ratchets/src-top-level.tsv: scripts/ratchets/namespaces.tsv has 1 "
                "namespace rows, fewer than the 2 allowed; lower namespace_rows to 1",
            ],
        )

    def test_malformed_or_incomplete_ceiling_file_raises_ratchet_error(self):
        for body in (
            "src_top_level_modules\t2\n",
            "src_top_level_modules\ttwo\nnamespace_rows\t2\n",
            "unknown_key\t2\nsrc_top_level_modules\t2\nnamespace_rows\t2\n",
            "src_top_level_modules\t2\nsrc_top_level_modules\t2\nnamespace_rows\t2\n",
        ):
            with self.subTest(body=body):
                self.ws.write(ratchets.SRC_TOP_LEVEL, body)
                with self.assertRaises(ratchets.RatchetError):
                    self.ws.check()

    def test_repository_ceiling_blocks_a_new_top_level_module_with_full_metadata(self):
        from pathlib import Path

        ws = Workspace(self)
        repo = Path(HERE).parents[1]
        rows = (repo / ratchets.NAMESPACES).read_text()
        arch = (repo / ratchets.ARCHITECTURE).read_text()
        caps = (repo / ratchets.SRC_TOP_LEVEL).read_text()
        ws.write(ratchets.NAMESPACES, rows)
        ws.write(ratchets.ARCHITECTURE, arch)
        ws.write(ratchets.SRC_TOP_LEVEL, caps)
        namespaces = ratchets.parse_namespaces(rows, ratchets.NAMESPACES)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        ws.write("src/lib.rs", "")
        self.assertEqual(ws.check()[0], [])

        cap = len(namespaces.layer)
        ws.write("src/planted.rs", "")
        ws.write(ratchets.NAMESPACES, rows + "namespace\tplanted\tapplication\n")
        ws.write(
            ratchets.ARCHITECTURE,
            arch.replace("| | `swarm` | the swarm launcher |",
                         "| | `swarm` | the swarm launcher |\n| | `planted` | planted |"),
        )
        failures = ws.check()[0]
        self.assertEqual(
            failures,
            [
                f"src/ has {cap + 1} top-level modules, {cap} allowed; put the new module under "
                "its owning namespace (docs/architecture.md), don't add a top-level one",
                f"scripts/ratchets/namespaces.tsv: {cap + 1} namespace rows, {cap} allowed; put "
                "the new module under its owning namespace (docs/architecture.md), don't add a "
                "top-level one",
            ],
        )


class PlantedSliceViolations(unittest.TestCase):
    """Planted-violation proofs for the 7 landed #1297 layout slices."""

    def test_slice_time_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\ttime\tutility\n"
            "role\ttime::clock\tfeature\n"
            "role\ttime::local_day\tfeature\n"
            "role\ttime::zone\tfeature\n"
            "namespace\ttext\tutility\n"
            "namespace\tfs\tinfrastructure\n"
            "namespace\tperson\tapplication\n"
            "role\tperson::today\tmodule\n",
        )
        ws.write("src/lib.rs", "mod time;\nmod text;\nmod fs;\nmod person;\n")
        ws.write(
            "src/time.rs",
            "pub(crate) mod clock;\nmod local_day;\nmod zone;\n"
            "pub(crate) use local_day::local_midnight_ms;\npub(crate) use zone::Zone;\n",
        )
        ws.write("src/time/clock.rs", "pub(crate) fn now() {}\n")
        ws.write("src/time/local_day.rs", "use super::zone::Zone;\n")
        ws.write("src/time/zone.rs", "use crate::time::clock::now;\n")
        ws.write("src/text.rs", "")
        ws.write("src/fs.rs", "")
        ws.write("src/person/mod.rs", "pub(crate) mod today;\n")
        ws.write("src/person/today.rs", "use crate::time::clock::now;\n")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/time/clock.rs",
                "use super::local_day;\n",
                "src/time/clock.rs: module time::clock now depends on time::local_day, a new cycle edge",
            ),
            (
                "src/time/clock.rs",
                "use super::zone;\n",
                "src/time/clock.rs: module time::clock now depends on time::zone, a new cycle edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::fs;\n",
                "src/time/clock.rs: module time::clock now depends on fs, a new outward (utility -> infrastructure) edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::text;\n",
                "src/time/clock.rs: module time::clock now depends on text, a new same-layer (utility, no `allow time text` row) edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::person::today;\n",
                "src/time/clock.rs: module time::clock now depends on person::today, a new cycle edge",
            ),
        ]
        for path, code, expected in cases:
            with self.subTest(code=code.strip()):
                ws.write(path, code)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, "pub(crate) fn now() {}\n")
        self.assertEqual(ws.check(), ([], []))

    def test_slice_install_user_install_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tinstall\tinfrastructure\n"
            "role\tinstall::user_install\tmodule\n"
            "role\tinstall::service\tmodule\n"
            "namespace\tfs\tinfrastructure\n"
            "role\tfs::settings_file\tfeature\n"
            "namespace\tgit\tinfrastructure\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tinstall\tfs::settings_file\n"
            "allow\tinstall::user_install\tfs\n"
            "allow\tinstall::user_install\tinstall\n"
            "allow\tinstall::service\tinstall::user_install\n",
        )
        ws.write("src/lib.rs", "mod install;\nmod fs;\nmod git;\nmod daemon;\n")
        ws.write("src/install.rs", "mod plan;\npub(crate) mod service;\npub(crate) mod user_install;\n")
        ws.write("src/install/plan.rs", "use crate::fs::settings_file;\n")
        ws.write("src/install/user_install.rs", "pub(crate) mod detect;\nuse crate::fs;\nuse crate::install::plan;\n")
        ws.write("src/install/user_install/detect.rs", "use super::plan;\n")
        ws.write("src/install/service.rs", "use super::user_install;\n")
        ws.write("src/fs.rs", "pub(crate) mod settings_file;\n")
        ws.write("src/fs/settings_file.rs", "")
        ws.write("src/git.rs", "")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use super::super::service;\n",
                "src/install/user_install.rs: module install::user_install now depends on install::service, a new cycle edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::fs::settings_file;\n",
                "src/install/user_install.rs: module install::user_install now depends on fs::settings_file, "
                "a new same-layer (infrastructure, no `allow install::user_install fs::settings_file` row) edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::git;\n",
                "src/install/user_install.rs: module install::user_install now depends on git, "
                "a new same-layer (infrastructure, no `allow install::user_install git` row) edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::daemon;\n",
                "src/install/user_install.rs: module install::user_install now depends on daemon, "
                "a new outward (infrastructure -> interface) edge",
            ),
            (
                "src/install/plan.rs",
                "use crate::fs::settings_file;\n",
                "use super::user_install;\n",
                "src/install.rs: module install now depends on install::user_install, a new cycle edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_ipc_client_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tipc\tinfrastructure\n"
            "role\tipc::client\tmodule\n"
            "role\tipc::autostart\tmodule\n"
            "namespace\tfs\tinfrastructure\n"
            "role\tfs::settings_file\tfeature\n"
            "namespace\tgit\tinfrastructure\n"
            "namespace\tinstall\tinfrastructure\n"
            "namespace\tlanding\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tipc::client\tfs\n"
            "allow\tipc::autostart\tipc::client\n"
            "allow\tinstall\tfs::settings_file\n",
        )
        ws.write(
            "src/lib.rs",
            "mod ipc;\nmod fs;\nmod git;\nmod install;\nmod landing;\nmod daemon;\nuse ipc::client;\n",
        )
        ws.write("src/ipc/mod.rs", "pub(crate) mod autostart;\npub(crate) mod client;\n")
        ws.write("src/ipc/client.rs", "use crate::fs;\n")
        ws.write("src/ipc/autostart.rs", "use super::client;\n")
        ws.write("src/fs.rs", "pub(crate) mod settings_file;\n")
        ws.write("src/fs/settings_file.rs", "")
        ws.write("src/git.rs", "")
        ws.write("src/install.rs", "use crate::fs::settings_file;\n")
        ws.write("src/landing.rs", "use crate::client;\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use super::autostart;\n",
                "src/ipc/client.rs: module ipc::client now depends on ipc::autostart, a new cycle edge",
            ),
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use crate::fs::settings_file;\n",
                "src/ipc/client.rs: module ipc::client now depends on fs::settings_file, "
                "a new same-layer (infrastructure, no `allow ipc::client fs::settings_file` row) edge",
            ),
            (
                "src/git.rs",
                "",
                "use crate::client;\n",
                "src/git.rs: module git now depends on ipc::client, "
                "a new same-layer (infrastructure, no `allow git ipc::client` row) edge",
            ),
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use crate::daemon;\n",
                "src/ipc/client.rs: module ipc::client now depends on daemon, "
                "a new outward (infrastructure -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_person_value_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tperson\tapplication\n"
            "role\tperson::today\tmodule\n"
            "role\tperson::report\tmodule\n"
            "role\tperson::value\tmodule\n"
            "namespace\tdispatch\tapplication\n"
            "namespace\tlanding\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tperson::value\tperson::today\n"
            "allow\tlanding\tperson::value\n",
        )
        ws.write(
            "src/lib.rs",
            "mod person;\nmod dispatch;\nmod landing;\nmod daemon;\nuse person::value;\n",
        )
        ws.write("src/person/mod.rs", "pub(crate) mod today;\npub(crate) mod report;\npub(crate) mod value;\n")
        ws.write("src/person/today.rs", "")
        ws.write("src/person/report.rs", "")
        ws.write("src/person/value/mod.rs", "mod history;\nuse super::today;\n")
        ws.write("src/person/value/history.rs", "")
        ws.write("src/dispatch.rs", "")
        ws.write("src/landing.rs", "use crate::value;\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/person/value/history.rs",
                "",
                "use super::super::report;\n",
                "src/person/value/mod.rs: module person::value now depends on person::report, "
                "a new same-layer (application, no `allow person::value person::report` row) edge",
            ),
            (
                "src/person/today.rs",
                "",
                "use super::value;\n",
                "src/person/today.rs: module person::today now depends on person::value, a new cycle edge",
            ),
            (
                "src/dispatch.rs",
                "",
                "use crate::value;\n",
                "src/dispatch.rs: module dispatch now depends on person::value, "
                "a new same-layer (application, no `allow dispatch person::value` row) edge",
            ),
            (
                "src/person/value/history.rs",
                "",
                "use crate::daemon;\n",
                "src/person/value/mod.rs: module person::value now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_checks_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tchecks\tapplication\n"
            "role\tchecks::auto_check\tmodule\n"
            "role\tchecks::definitions\tmodule\n"
            "namespace\tintegrate\tapplication\n"
            "namespace\tbriefing\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tchecks\tchecks::definitions\n"
            "allow\tchecks::auto_check\tintegrate\n",
        )
        ws.write("src/lib.rs", "mod checks;\nmod integrate;\nmod briefing;\nmod daemon;\n")
        ws.write(
            "src/checks/mod.rs",
            "pub(crate) mod auto_check;\npub(crate) mod definitions;\npub use definitions::lines;\n",
        )
        ws.write("src/checks/auto_check.rs", "mod build_errors;\nmod timing;\nuse crate::integrate;\n")
        ws.write("src/checks/auto_check/build_errors.rs", "")
        ws.write("src/checks/auto_check/timing.rs", "")
        ws.write("src/checks/definitions.rs", "")
        ws.write("src/integrate.rs", "")
        ws.write("src/briefing.rs", "")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/checks/auto_check/timing.rs",
                "",
                "use super::super::definitions;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on checks::definitions, "
                "a new same-layer (application, no `allow checks::auto_check checks::definitions` row) edge",
            ),
            (
                "src/checks/auto_check/build_errors.rs",
                "",
                "use crate::briefing;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on briefing, "
                "a new same-layer (application, no `allow checks::auto_check briefing` row) edge",
            ),
            (
                "src/checks/definitions.rs",
                "",
                "use crate::integrate;\n",
                "src/checks/definitions.rs: module checks::definitions now depends on integrate, "
                "a new same-layer (application, no `allow checks::definitions integrate` row) edge",
            ),
            (
                "src/integrate.rs",
                "",
                "use crate::checks::auto_check;\n",
                "src/integrate.rs: module integrate now depends on checks::auto_check, a new cycle edge",
            ),
            (
                "src/checks/auto_check/timing.rs",
                "",
                "use crate::daemon;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_work_mix_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\twork_mix\tapplication\n"
            "role\twork_mix::issue_areas\tmodule\n"
            "role\twork_mix::policy\tmodule\n"
            "namespace\thook\tapplication\n"
            "namespace\tdispatch\tapplication\n"
            "namespace\tperson\tapplication\n"
            "role\tperson::value\tmodule\n"
            "namespace\tdaemon\tinterface\n"
            "allow\twork_mix::policy\twork_mix::issue_areas\n"
            "allow\thook\twork_mix::issue_areas\n"
            "allow\tdispatch\twork_mix::issue_areas\n"
            "allow\tdispatch\twork_mix::policy\n"
            "allow\tperson::value\twork_mix::issue_areas\n"
            "allow\tperson::value\twork_mix::policy\n",
        )
        ws.write("src/lib.rs", "mod work_mix;\nmod hook;\nmod dispatch;\nmod person;\nmod daemon;\n")
        ws.write("src/work_mix/mod.rs", "pub(crate) mod issue_areas;\npub(crate) mod policy;\n")
        ws.write("src/work_mix/issue_areas.rs", "")
        ws.write("src/work_mix/policy.rs", "use super::issue_areas;\n")
        ws.write("src/hook.rs", "use crate::work_mix::issue_areas;\n")
        ws.write("src/dispatch.rs", "use crate::work_mix::{issue_areas, policy};\n")
        ws.write("src/person/mod.rs", "pub(crate) mod value;\n")
        ws.write("src/person/value/mod.rs", "use crate::work_mix::{issue_areas, policy};\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/work_mix/issue_areas.rs",
                "",
                "use super::policy;\n",
                "src/work_mix/issue_areas.rs: module work_mix::issue_areas now depends on work_mix::policy, a new cycle edge",
            ),
            (
                "src/work_mix/policy.rs",
                "use super::issue_areas;\n",
                "use crate::dispatch;\n",
                "src/work_mix/policy.rs: module work_mix::policy now depends on dispatch, a new cycle edge",
            ),
            (
                "src/hook.rs",
                "use crate::work_mix::issue_areas;\n",
                "use crate::work_mix::policy;\n",
                "src/hook.rs: module hook now depends on work_mix::policy, "
                "a new same-layer (application, no `allow hook work_mix::policy` row) edge",
            ),
            (
                "src/dispatch.rs",
                "use crate::work_mix::{issue_areas, policy};\n",
                "use crate::person::value;\n",
                "src/dispatch.rs: module dispatch now depends on person::value, "
                "a new same-layer (application, no `allow dispatch person::value` row) edge",
            ),
            (
                "src/work_mix/policy.rs",
                "use super::issue_areas;\n",
                "use crate::daemon;\n",
                "src/work_mix/policy.rs: module work_mix::policy now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_core_shared_operations_planted_violations(self):
        ws = Workspace(self)
        ws.write("src/lib.rs", "")
        ws.write("crates/langspan-core/Cargo.toml", '[package]\nname = "langspan-core"\n')
        ws.write(
            "crates/langspan-core/src/lib.rs",
            "mod messages;\nmod notices;\nmod sessions;\nmod shared;\n"
            "pub use notices::delivery::in_flight_delivered;\n",
        )
        ws.write("crates/langspan-core/src/shared.rs", "pub(crate) fn is_zero(v: &u32) -> bool { *v == 0 }\n")
        ws.write("crates/langspan-core/src/messages.rs", "pub(crate) mod reach;\n")
        ws.write("crates/langspan-core/src/messages/reach.rs", "pub(crate) fn owed_to() -> bool { true }\n")
        ws.write("crates/langspan-core/src/notices.rs", "pub(crate) mod delivery;\n")
        ws.write("crates/langspan-core/src/notices/delivery.rs", "pub fn in_flight_delivered() {}\n")
        ws.write("crates/langspan-core/src/sessions.rs", "pub(crate) mod activity;\n")
        ws.write("crates/langspan-core/src/sessions/activity.rs", "pub(crate) fn look() {}\n")
        ws.write("scripts/ratchets/baseline/crates/langspan-core/src/notices/delivery.rs.tsv", "pub\t1\n")
        ws.write(ratchets.STRING_ERRORS, "langspan-core\t0\n")
        ws.write(ratchets.STR_IDS, "langspan-core\t0\n")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "crates/langspan-core/src/messages/reach.rs",
                "pub(crate) fn owed_to() -> bool { true }\n",
                'pub(crate) fn owed_to() { std::process::Command::new("git"); }\n',
                "crates/langspan-core/src/messages/reach.rs:1: direct git outside its owner",
            ),
            (
                "crates/langspan-core/src/notices/delivery.rs",
                "pub fn in_flight_delivered() {}\n",
                "pub fn in_flight_delivered() { rusqlite::Connection::open(p); }\n",
                "crates/langspan-core/src/notices/delivery.rs:1: direct sql outside its owner",
            ),
            (
                "crates/langspan-core/src/sessions/activity.rs",
                "pub(crate) fn look() {}\n",
                "pub(crate) fn look() { std::thread::sleep(d); }\n",
                "crates/langspan-core/src/sessions/activity.rs:1: sleep count 1 exceeds baseline 0",
            ),
            (
                "crates/langspan-core/src/messages/reach.rs",
                "pub(crate) fn owed_to() -> bool { true }\n",
                "pub fn leaked() {}\n",
                "crate langspan-core: 2 pub items, baseline 1, 1 more",
            ),
            (
                "crates/langspan-core/src/sessions/activity.rs",
                "pub(crate) fn look() {}\n",
                "pub(crate) fn look(session_id: &str) {}\n",
                "crate langspan-core: 1 signatures with a `&str` ID parameter, baseline 0",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, expected=expected):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))


class ScriptsOwnersRatchet(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("scripts/a.py", "print('a')\n")
        self.ws.write("scripts/tools/helper.py", "print('helper')\n")
        self.ws.write("scripts/manual_only.sh", "echo ok\n")
        self.ws.write(".github/workflows/ci.yml", "run: python3 scripts/a.py\n")
        self.ws.write("tests/tools.rs", 'let _ = ("scripts/tools", "scripts/ratchets");\n')
        self.ws.write("docs/run.md", "Run `bash scripts/manual_only.sh`.\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "# scripts/ ownership\n"
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )

    def test_matching_table_and_ceiling_passes(self):
        self.assertEqual(self.ws.check(), ([], []))

    def test_missing_owner_row_fails_with_rule_and_fix(self):
        self.ws.write("scripts/unlisted.py", "")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t5\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/unlisted.py: no owner row; add it to scripts/ratchets/scripts-owners.tsv "
                "with its owner and the file that runs it",
            ],
        )

    def test_stale_owner_row_fails_with_rule_and_fix(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/gone.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/ratchets/scripts-owners.tsv: scripts/gone.py does not exist; "
                "remove its row and lower the ceiling",
            ],
        )

    def test_missing_consumer_or_unmentioned_script_fails(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/missing.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/a.py: consumer .github/workflows/missing.yml does not exist; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
            ],
        )
        self.ws.write(".github/workflows/ci.yml", "run: echo nothing\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/a.py: consumer .github/workflows/ci.yml does not mention a.py; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
            ],
        )

    def test_manual_row_without_a_doc_is_refused(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/manual_only.sh\thook\tmanual\n",
        )
        with self.assertRaisesRegex(
            ratchets.RatchetError,
            r"scripts/manual_only\.sh is run by hand; name the doc that tells a person to run it",
        ):
            ratchets.load_scripts_owners(self.ws.root)

    def test_self_consumer_and_manual_doc_validation(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\tscripts/a.py\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/missing.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\tscripts/tools/helper.py\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/a.py: consumer scripts/a.py cannot be inside scripts/a.py; "
                "point scripts/ratchets/scripts-owners.tsv to an external caller",
                "scripts/manual_only.sh: consumer docs/missing.md does not exist; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
                "scripts/tools: consumer scripts/tools/helper.py cannot be inside scripts/tools; "
                "point scripts/ratchets/scripts-owners.tsv to an external caller",
            ],
        )
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(self.ws.check(), ([], []))

    def test_ceiling_blocks_growth_even_with_valid_row_and_requires_shrinking(self):
        self.ws.write("scripts/extra.py", "")
        self.ws.write(".github/workflows/ci.yml", "run: python3 scripts/a.py && python3 scripts/extra.py\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/extra.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/ has 5 entries, 4 allowed; fold new tooling into an existing script "
                "or retire one before adding to scripts/",
            ],
        )
        self.ws.remove("scripts/extra.py")
        self.ws.remove("scripts/a.py")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/ratchets/scripts-owners.tsv: scripts/ has 3 entries, fewer than the "
                "4 allowed; lower ceiling to 3",
            ],
        )

    def test_malformed_scripts_owners_raises_ratchet_error(self):
        for body in (
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\tfour\nscripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\n",
            "ceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\textra\n",
            "ceiling\t4\nscripts/sub/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t../outside.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t/abs/path.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\nscripts/a.py\tcli\ttests/tools.rs\n",
        ):
            with self.subTest(body=body):
                self.ws.write(ratchets.SCRIPTS_OWNERS, body)
                with self.assertRaises(ratchets.RatchetError):
                    self.ws.check()

    def test_repository_scripts_owners_passes_and_blocks_planted_violations(self):
        from pathlib import Path

        repo = Path(HERE).parents[1]
        self.assertEqual(ratchets.scripts_owners_failures(str(repo)), [])
        ceiling, rows = ratchets.load_scripts_owners(str(repo))
        self.assertEqual(ceiling, len(rows))
        ws = Workspace(self)
        table = (repo / ratchets.SCRIPTS_OWNERS).read_text(encoding="utf-8")
        ws.write(ratchets.SCRIPTS_OWNERS, table)
        for path in rows:
            if path != "scripts/ratchets":
                ws.write(path, "")
        for _, consumer in rows.values():
            if consumer is not None:
                ws.write(consumer, (repo / consumer).read_text(encoding="utf-8", errors="replace"))
        self.assertEqual(ratchets.scripts_owners_failures(ws.root), [])

        ws.write("scripts/planted.py", "")
        ws.write(
            ratchets.SCRIPTS_OWNERS,
            table + "scripts/planted.py\tchecks\t.github/workflows/check.yml\n",
        )
        ws.write(
            ".github/workflows/check.yml",
            (repo / ".github/workflows/check.yml").read_text(encoding="utf-8") + "\n# planted.py\n",
        )
        self.assertEqual(
            ratchets.scripts_owners_failures(ws.root),
            [
                f"scripts/ has {ceiling + 1} entries, {ceiling} allowed; fold new tooling into "
                "an existing script or retire one before adding to scripts/",
            ],
        )


class Interface(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ratchets.main(["ratchets.py", *args])
        return code, out.getvalue(), err.getvalue()

    def test_exit_status_says_whether_the_check_passed(self):
        self.assertEqual(self.run_main("--check", self.ws.root)[0], 0)
        self.ws.write("src/a.rs", fn("long", 151))
        code, out, _ = self.run_main("--check", self.ws.root)
        self.assertEqual(code, 1)
        self.assertIn("FAILED: src/a.rs: fn long", out)
        self.assertIn("ratchets: 2 failed", out)

    def test_a_malformed_baseline_names_the_file_and_line(self):
        self.ws.write("scripts/ratchets/baseline/src/lib.rs.tsv", "lines\t10\nlines 12\n")
        code, _, err = self.run_main("--check", self.ws.root)
        self.assertEqual(code, 2)
        self.assertIn("scripts/ratchets/baseline/src/lib.rs.tsv:2: expected", err)

    def test_usage_errors(self):
        self.assertEqual(self.run_main()[0], 2)
        self.assertEqual(self.run_main("--tighten")[0], 2)
        code, _, err = self.run_main("--record", "src/nope.rs", "--root", self.ws.root)
        self.assertEqual(code, 2)
        self.assertIn("src/nope.rs: not a measured source file", err)


class ShellScriptUsageTests(unittest.TestCase):
    REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
    SCRIPTS = (
        ("sh", "packaging/homebrew/render-formula.sh", "VERSION SHA256SUMS"),
        ("bash", "scripts/capture-codex.sh", "CODEX_HOME"),
        ("bash", "scripts/capture-cursor.sh", "--trust"),
        ("bash", "scripts/coverage.sh", "coverage.sh"),
        ("bash", "scripts/golden-stores.sh", "RELEASE_REF"),
        ("sh", "scripts/homebrew-formula.sh", "SHA256SUMS"),
        ("sh", "scripts/install.sh", "LANGSPAN_NO_SETUP"),
        ("bash", "scripts/measure-ci.sh", "--since"),
        ("bash", "scripts/release-fixtures.sh", "--check"),
        ("sh", "scripts/test-foreign-home.sh", "LANGSPAN_TEST_STAGE"),
    )

    def test_shell_scripts_print_usage_on_help(self):
        for shell, rel, needle in self.SCRIPTS:
            script = os.path.join(self.REPO, rel)
            for flag in ("-h", "--help"):
                with self.subTest(script=rel, flag=flag):
                    done = subprocess.run([shell, script, flag], capture_output=True, text=True, timeout=10)
                    self.assertEqual(done.returncode, 0, done.stderr)
                    self.assertIn(needle, done.stdout)

    def test_render_formula_validates_argument_count(self):
        script = os.path.join(self.REPO, "packaging/homebrew/render-formula.sh")
        done = subprocess.run(["sh", script], capture_output=True, text=True, timeout=10)
        self.assertEqual(done.returncode, 2)
        self.assertIn("VERSION SHA256SUMS", done.stderr)


if __name__ == "__main__":
    unittest.main()
