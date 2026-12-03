"""Run the fixture controls without any host or model calls."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fixtures


def local_probe(program, source, public_test):
    with tempfile.TemporaryDirectory() as name:
        directory = Path(name)
        for filename, contents in (("solution.py", source), ("test.py", public_test), ("probe.py", program)):
            (directory / filename).write_text(contents)
        return subprocess.run([sys.executable, "-B", "probe.py"], cwd=directory, capture_output=True,
                              text=True, timeout=5, check=True).stdout


class Controls(unittest.TestCase):
    def test_controls(self):
        for task, entry in fixtures.TASKS.items():
            with self.subTest(task=task):
                before = fixtures.evaluate(task, entry["source"], entry["test"], local_probe)
                after = fixtures.evaluate(task, fixtures.REFERENCES[task],
                                          fixtures.REFERENCE_TESTS[task], local_probe)
                self.assertFalse(before["passed"], before)
                self.assertTrue(after["passed"], after)
                self.assertGreater(after["checks"], 1)

    def test_central_rate_must_actually_reach_every_output(self):
        source = fixtures.REFERENCES["architecture"].replace(
            'return {"total": quote(units)}',
            'quote(units)\n    return {"total": 5 + units + units + units}')
        result = fixtures.evaluate("architecture", source, fixtures.REFERENCE_TESTS["architecture"], local_probe)
        self.assertFalse(result["passed"])
        self.assertEqual(result["detail"], "one rate change must reach every output")

    def test_missing_or_invalid_output(self):
        for task, entry in fixtures.TASKS.items():
            for reply in ("", "false", "{}", "[]", "NaN"):
                with self.subTest(task=task, reply=reply):
                    report = fixtures.evaluate(task, entry["source"], entry["test"], lambda *args: reply)
                    self.assertFalse(report["passed"])


if __name__ == "__main__":
    unittest.main()
