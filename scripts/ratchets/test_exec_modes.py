"""Unit tests of the test executable write and raw exec mode ratchets.

    python3 -I -B scripts/ratchets/test_exec_modes.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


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
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn(ratchets.TEST_BIN_WRITES, improvements[0])
        self.assertIn("tests/data.rs", improvements[0])

    def test_bin_write_lower_count_prints_improved_and_tightens(self):
        import contextlib
        import io

        self.ws.write(ratchets.TEST_BIN_WRITES, "tests/a.rs\t2\ntests/b.rs\t1\n")
        self.ws.write(
            "tests/a.rs",
            'fn f(base: &Path) {\n    fs::write(base.join("bin/open.json"), "{}").unwrap();\n}\n',
        )
        self.ws.write("tests/b.rs", "fn f() {}\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", self.ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: scripts/ratchets/test-bin-writes.tsv:", out.getvalue())

        self.ws.tighten(ratchets.TEST_BIN_WRITES)
        with open(os.path.join(self.ws.root, ratchets.TEST_BIN_WRITES), encoding="utf-8") as f:
            self.assertEqual(f.read(), "tests/a.rs\t1\n")
        self.assertEqual(self.ws.check(), ([], []))

        self.ws.write(
            "tests/a.rs",
            'fn f(base: &Path) {\n'
            '    fs::write(base.join("bin/a.json"), "{}").unwrap();\n'
            '    fs::write(base.join("bin/b.json"), "{}").unwrap();\n'
            '}\n',
        )
        self.ws.tighten(ratchets.TEST_BIN_WRITES)
        with open(os.path.join(self.ws.root, ratchets.TEST_BIN_WRITES), encoding="utf-8") as f:
            self.assertEqual(f.read(), "tests/a.rs\t1\n")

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
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn(f"{ratchets.TEST_EXEC_MODES}: tests/raw.rs has 0 hand-made executables, allowlist 4", improvements[0])

    def test_raw_exec_modes_lower_count_prints_improved_and_tightens(self):
        import contextlib
        import io

        self.ws.write(ratchets.TEST_EXEC_MODES, "# exec modes\ntests/a.rs\t2\ntests/b.rs\t1\n")
        self.ws.write(
            "tests/a.rs",
            'fn f(o: &mut OpenOptions) { o.mode(0o755); }\n',
        )
        self.ws.write("tests/b.rs", "fn f() {}\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", self.ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: scripts/ratchets/test-exec-modes.tsv:", out.getvalue())

        self.ws.tighten(ratchets.TEST_EXEC_MODES)
        with open(os.path.join(self.ws.root, ratchets.TEST_EXEC_MODES), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# exec modes\ntests/a.rs\t1\n")
        self.assertEqual(self.ws.check(), ([], []))

        self.ws.write(
            "tests/a.rs",
            'fn f(o: &mut OpenOptions) { o.mode(0o755); o.mode(0o711); }\n',
        )
        self.ws.tighten(ratchets.TEST_EXEC_MODES)
        with open(os.path.join(self.ws.root, ratchets.TEST_EXEC_MODES), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# exec modes\ntests/a.rs\t1\n")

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


if __name__ == "__main__":
    unittest.main()
