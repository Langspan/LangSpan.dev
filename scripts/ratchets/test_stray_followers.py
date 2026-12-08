"""Unit tests for scripts/stray-followers.py."""

import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "stray-followers.py"
_spec = importlib.util.spec_from_file_location("stray_followers", SCRIPT)
stray_followers = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(stray_followers)


class StrayFollowers(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = os.path.realpath(directory.name)
        self.state = os.path.join(self.root, "case", "state")
        os.makedirs(self.state)

    def test_a_follower_whose_state_is_under_the_directory_is_a_stray(self):
        listing = (
            f"  101 /usr/local/bin/langspan promote --follow --state-dir {self.state}\n"
        )
        self.assertEqual(
            stray_followers.strays(self.root, listing),
            [("101", f"/usr/local/bin/langspan promote --follow --state-dir {self.state}")],
        )

    def test_followers_elsewhere_and_other_processes_are_not_strays(self):
        listing = (
            "  201 /usr/local/bin/langspan promote --follow --state-dir /elsewhere/state\n"
            f"  202 /usr/local/bin/langspan promote --state-dir {self.state}\n"
            f"  203 /usr/local/bin/langspan status --follow --state-dir {self.state}\n"
            f"  204 /usr/bin/other promote --follow --state-dir {self.state}\n"
            f"  205 /usr/local/bin/langspan promote --follow --state-dir {self.root}-sibling\n"
            "\n"
        )
        self.assertEqual(stray_followers.strays(self.root, listing), [])

    def test_a_missing_directory_is_a_usage_error(self):
        result = subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), os.path.join(self.root, "missing")],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage: python3 -I -B scripts/stray-followers.py DIR", result.stderr)


if __name__ == "__main__":
    unittest.main()
