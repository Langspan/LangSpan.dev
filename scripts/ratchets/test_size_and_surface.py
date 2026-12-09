"""Unit tests of lexing, file size, function length and public surface ratchets.

    python3 -I -B scripts/ratchets/test_size_and_surface.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, fn, ratchets  # noqa: E402 imported after the sys.path insert above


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


if __name__ == "__main__":
    unittest.main()
