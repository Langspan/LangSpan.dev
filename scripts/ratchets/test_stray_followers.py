"""Unit tests for scripts/stray-followers.py."""

import contextlib
import importlib.util
import io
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
            f"  101     1 /usr/local/bin/langspan promote --follow --state-dir {self.state}\n"
        )
        self.assertEqual(
            stray_followers.strays(self.root, listing),
            [("101", f"/usr/local/bin/langspan promote --follow --state-dir {self.state}")],
        )

    def test_followers_elsewhere_and_other_processes_are_not_strays(self):
        listing = (
            "  201     1 /usr/local/bin/langspan promote --follow --state-dir /elsewhere/state\n"
            f"  202     1 /usr/local/bin/langspan promote --state-dir {self.state}\n"
            f"  203     1 /usr/local/bin/langspan status --follow --state-dir {self.state}\n"
            f"  204     1 /usr/bin/other promote --follow --state-dir {self.state}\n"
            f"  205     1 /usr/local/bin/langspan promote --follow --state-dir {self.root}-sibling\n"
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
        self.assertIn("usage: python3 -I -B scripts/stray-followers.py [--record FILE | --baseline FILE] DIR...", result.stderr)

    def test_a_follower_whose_starter_still_runs_is_not_a_stray(self):
        listing = f"  301  4242 /usr/local/bin/langspan promote --follow --state-dir {self.state}\n"
        self.assertEqual(stray_followers.strays(self.root, listing), [])

    def test_an_orphaned_follower_running_before_the_tests_is_not_a_stray(self):
        listing = f"  401     1 /usr/local/bin/langspan promote --follow --state-dir {self.state}\n"
        self.assertEqual(stray_followers.strays(self.root, listing, frozenset({"401"})), [])

    def test_after_a_recorded_baseline_only_a_follower_orphaned_during_the_tests_is_reported(self):
        follow = f"/usr/local/bin/langspan promote --follow --state-dir {self.state}"
        before = f"  501     1 {follow}\n  502   777 {follow}\n"
        after = before + f"  503     1 {follow}\n  504   888 {follow}\n"
        recorded = os.path.join(self.root, "before")
        original = stray_followers.listing
        self.addCleanup(setattr, stray_followers, "listing", original)
        stray_followers.listing = lambda: before
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(stray_followers.main(["stray-followers.py", "--record", recorded, self.root]), 0)
        with open(recorded, encoding="utf-8") as pids:
            self.assertEqual(pids.read(), "501\n502\n")
        stray_followers.listing = lambda: after
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(io.StringIO()):
            status = stray_followers.main(["stray-followers.py", "--baseline", recorded, self.root])
        self.assertEqual(status, 1)
        self.assertEqual(printed.getvalue(), f"stray follower 503: {follow}\n")


if __name__ == "__main__":
    unittest.main()
