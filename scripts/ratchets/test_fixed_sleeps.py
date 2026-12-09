"""Unit tests for scripts/fixed-sleeps.py."""

import contextlib
import importlib.util
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "fixed-sleeps.py"


def _load_fixed_sleeps():
    spec = importlib.util.spec_from_file_location("_fixed_sleeps_under_test", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class FixedSleepsRatchet(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.tests = self.root / "tests"
        self.tests.mkdir()
        self.allowlist = self.root / "fixed-sleeps.tsv"
        self.mod = _load_fixed_sleeps()

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def run_check(self):
        out, err = io.StringIO(), io.StringIO()
        prev = os.getcwd()
        os.chdir(self.root)
        try:
            with (
                mock.patch.object(self.mod, "ALLOWLIST", str(self.allowlist)),
                contextlib.redirect_stdout(out),
                contextlib.redirect_stderr(err),
            ):
                code = self.mod.main(["fixed-sleeps.py", "tests"])
        finally:
            os.chdir(prev)
        return code, out.getvalue(), err.getvalue()

    def test_higher_count_fails_and_lower_count_prints_improved_and_passes(self):
        self.allowlist.write_text("tests/legacy.rs\t1\n", encoding="utf-8")
        self.write(
            "tests/legacy.rs",
            "fn a() {\n    std::thread::sleep(Duration::from_millis(250));\n}\n",
        )
        code, _, err = self.run_check()
        self.assertEqual(code, 0, err)

        self.write(
            "tests/legacy.rs",
            "fn a() {\n"
            "    std::thread::sleep(Duration::from_millis(250));\n"
            "    std::thread::sleep(Duration::from_secs(1));\n"
            "}\n",
        )
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("2 fixed sleep(s)", err)
        self.assertIn("1 allowed", err)

        self.write("tests/legacy.rs", "fn a() {}\n")
        code, out, err = self.run_check()
        self.assertEqual(code, 0, err)
        self.assertIn("improved: tests/legacy.rs: 0 fixed sleep(s), ceiling 1", out)
        self.assertEqual(err, "")


if __name__ == "__main__":
    unittest.main()
