"""Unit tests of scripts/ratchets.py CLI interface and shell script usage.

    python3 -I -B scripts/ratchets/test_interface.py
"""
import contextlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, fn, ratchets  # noqa: E402 imported after the sys.path insert above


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
        self.assertEqual(self.run_main("--tighten", "--all", "src/a.rs")[0], 2)
        self.assertEqual(self.run_main("--record", "--all")[0], 2)
        code, _, err = self.run_main("--record", "src/nope.rs", "--root", self.ws.root)
        self.assertEqual(code, 2)
        self.assertIn("src/nope.rs: not a measured source file", err)

    def test_tighten_all_lowers_tables_and_never_writes_fixed_sleeps(self):
        self.ws.write("src/a.rs", "fn a() {}\n")
        self.ws.write("src/b.rs", "fn b() {}\n")
        self.ws.write(ratchets.WALL_CLOCK, "src/a.rs\t1\n")
        self.ws.write(ratchets.STDOUT_ALLOWLIST, "src/a.rs\t1\n")
        self.ws.write(ratchets.RESTRICTED_COUNTS, "process\tsrc/a.rs\t1\n")
        self.ws.write(ratchets.SRC_TOP_LEVEL, "src_top_level_modules\t3\nnamespace_rows\t3\n")
        self.ws.write(ratchets.NAMESPACES, "namespace\ta\tutility\nnamespace\tb\tutility\n")
        self.ws.write("scripts/a.py", "")
        self.ws.write(".github/workflows/ci.yml", "scripts/a.py\n")
        self.ws.write("tests/tools.rs", "scripts/ratchets\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t5\nscripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n",
        )
        self.ws.write(ratchets.TEST_EXEC_MODES, "tests/tools.rs\t1\n")
        self.ws.write(ratchets.TEST_BIN_WRITES, "tests/tools.rs\t1\n")
        self.ws.write(ratchets.STRING_ERRORS, "langspan\t2\n")
        self.ws.write(ratchets.STR_IDS, "core\t2\n")
        self.ws.write(ratchets.LIB_ALIASES, "# header\nuse b::gone;\tsrc/frozen.rs\n")
        self.ws.write("scripts/fixed-sleeps.tsv", "tests/tools.rs\t2\n")

        code, _, err = self.run_main("--tighten", "--all", "--root", self.ws.root)
        self.assertEqual(code, 0, err)
        for empty_table in (
            ratchets.WALL_CLOCK,
            ratchets.STDOUT_ALLOWLIST,
            ratchets.RESTRICTED_COUNTS,
            ratchets.TEST_EXEC_MODES,
            ratchets.TEST_BIN_WRITES,
        ):
            with open(os.path.join(self.ws.root, empty_table), encoding="utf-8") as f:
                self.assertEqual(f.read(), "", empty_table)
        with open(os.path.join(self.ws.root, ratchets.SRC_TOP_LEVEL), encoding="utf-8") as f:
            self.assertEqual(f.read(), "src_top_level_modules\t2\nnamespace_rows\t2\n")
        with open(os.path.join(self.ws.root, ratchets.SCRIPTS_OWNERS), encoding="utf-8") as f:
            self.assertIn("ceiling\t3\n", f.read())
        with open(os.path.join(self.ws.root, ratchets.STRING_ERRORS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "langspan\t0\n")
        with open(os.path.join(self.ws.root, ratchets.STR_IDS), encoding="utf-8") as f:
            self.assertEqual(f.read(), "core\t0\n")
        with open(os.path.join(self.ws.root, ratchets.LIB_ALIASES), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# header\n")
        with open(os.path.join(self.ws.root, "scripts/fixed-sleeps.tsv"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "tests/tools.rs\t2\n")

        code, _, err = self.run_main("--tighten", "scripts/fixed-sleeps.tsv", "--root", self.ws.root)
        self.assertEqual(code, 0, err)
        with open(os.path.join(self.ws.root, "scripts/fixed-sleeps.tsv"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "tests/tools.rs\t2\n")

    def test_a_missing_rule_module_fails_check(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        scripts_dir = os.path.dirname(HERE)
        dst_scripts = os.path.join(scratch.name, "scripts")
        os.makedirs(dst_scripts)
        shutil.copy2(os.path.join(scripts_dir, "ratchets.py"), os.path.join(dst_scripts, "ratchets.py"))
        dst_rules = os.path.join(dst_scripts, "ratchets", "rules")
        shutil.copytree(
            os.path.join(HERE, "rules"),
            dst_rules,
            ignore=shutil.ignore_patterns("__pycache__"),
        )
        os.remove(os.path.join(dst_rules, "wall_clock.py"))
        done = subprocess.run(
            [sys.executable, "-I", "-B", os.path.join(dst_scripts, "ratchets.py"), "--check", self.ws.root],
            capture_output=True, text=True, timeout=10,
        )
        self.assertNotEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("RatchetError", done.stderr)
        self.assertIn("wall_clock", done.stderr)
        self.assertIn("RULE_ORDER", done.stderr)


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
