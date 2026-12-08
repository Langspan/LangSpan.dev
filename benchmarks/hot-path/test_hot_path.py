import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent


@unittest.skipIf(os.name == "nt", "AF_UNIX sun_path byte limit applies only on Unix")
class HotPathSocketLimitTest(unittest.TestCase):
    def test_bench_rejects_overlong_base_before_creating_repo(self):
        with tempfile.TemporaryDirectory(prefix="hp-") as tmp:
            long_base = Path(tmp) / ("a" * 95)
            long_base.mkdir()
            done = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "bench.py"),
                 "--langspan", "/nonexistent/langspan", "--base", str(long_base),
                 "--files", "10", "--dirty", "2", "--peers", "1", "--samples", "1"],
                capture_output=True, text=True, timeout=10,
            )
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("100", done.stderr)
            self.assertEqual(list(long_base.iterdir()), [])

    def test_notice_latency_rejects_overlong_base_before_creating_repo(self):
        with tempfile.TemporaryDirectory(prefix="nl-") as tmp:
            long_base = Path(tmp) / ("a" * 95)
            long_base.mkdir()
            done = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "notice_latency.py"),
                 "--langspan", "/nonexistent/langspan", "--base", str(long_base),
                 "--samples", "1"],
                capture_output=True, text=True, timeout=10,
            )
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("100", done.stderr)
            self.assertEqual(list(long_base.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
