"""Unit tests of the Result<_, String> and &str ID parameter ratchets.

    python3 -I -B scripts/ratchets/test_signatures.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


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

    def test_tighten_lowers_string_errors_and_never_raises(self):
        self.ws.write("src/a.rs", "fn one() -> Result<(), String> { Ok(()) }\n")
        self.ws.write(
            "crates/core/src/lib.rs",
            "fn one() -> Result<u8, String> { Ok(0) }\nfn two() -> Result<u8, String> { Ok(0) }\n",
        )
        self.ws.write(ratchets.STRING_ERRORS, "# header\nlangspan\t4\ncore\t1\n")
        self.ws.tighten(ratchets.STRING_ERRORS)
        with open(os.path.join(self.ws.root, ratchets.STRING_ERRORS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# header\nlangspan\t1\ncore\t1\n")

        self.ws.write("src/a.rs", "fn ok() {}\n")
        self.ws.tighten(ratchets.STRING_ERRORS)
        with open(os.path.join(self.ws.root, ratchets.STRING_ERRORS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# header\nlangspan\t0\ncore\t1\n")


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

    def test_tighten_lowers_str_ids_and_never_raises(self):
        self.ws.write("crates/core/src/lib.rs", "fn one(workspace_id: &str) {}\n")
        self.ws.write("src/a.rs", "fn a(session_id: &str) {}\nfn b(workspace_id: &str) {}\n")
        self.ws.write(ratchets.STR_IDS, "# header\ncore\t3\nlangspan\t1\n")
        self.ws.tighten(ratchets.STR_IDS)
        with open(os.path.join(self.ws.root, ratchets.STR_IDS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# header\ncore\t1\nlangspan\t1\n")


if __name__ == "__main__":
    unittest.main()
