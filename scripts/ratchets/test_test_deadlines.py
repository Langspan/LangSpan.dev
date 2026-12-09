"""Unit tests for scripts/test-deadlines.py."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "test-deadlines.py"


class TestDeadlinesLint(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.tests = self.root / "tests"
        self.tests.mkdir()
        self.allowlist = self.root / "allowlist.tsv"
        self.allowlist.write_text("", encoding="utf-8")

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def run_lint(self, *extra):
        return subprocess.run(
            [
                sys.executable,
                "-I",
                "-B",
                str(SCRIPT),
                "tests",
                "--allowlist",
                str(self.allowlist),
                *extra,
            ],
            cwd=self.root,
            capture_output=True,
            text=True,
            timeout=10,
        )

    def test_flags_raw_sleeps_with_one_line_stderr_hint(self):
        self.write(
            "tests/x.rs",
            "fn a() {\n"
            "    std::thread::sleep(Duration::from_millis(50));\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 1)
        lines = res.stderr.strip().splitlines()
        self.assertEqual(len(lines), 1, res.stderr)
        self.assertEqual(
            lines[0],
            "tests/x.rs:2: raw sleep in a test; wait on the real signal with "
            "support::wait_for(...) (or mark a deliberate short-timeout test with // INVARIANT: why)",
        )

    def test_flags_tokio_and_bare_sleep(self):
        self.write(
            "tests/async_t.rs",
            "async fn a() {\n"
            "    tokio::time::sleep(Duration::from_millis(10)).await;\n"
            "    sleep(Duration::from_secs(1)).await;\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 1)
        lines = res.stderr.strip().splitlines()
        self.assertEqual(len(lines), 2, res.stderr)
        self.assertTrue(lines[0].startswith("tests/async_t.rs:2: raw sleep"))
        self.assertTrue(lines[1].startswith("tests/async_t.rs:3: raw sleep"))

    def test_exempts_tests_support_helpers(self):
        self.write(
            "tests/support/mod.rs",
            "pub fn wait() {\n"
            "    let d = Instant::now() + Duration::from_secs(1);\n"
            "    std::thread::sleep(Duration::from_millis(20));\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 0, res.stderr)

    def test_invariant_exemption_requires_a_reason(self):
        self.write(
            "tests/exempt.rs",
            "fn a() {\n"
            "    // INVARIANT: asserts 50 ms production timeout fires\n"
            "    std::thread::sleep(Duration::from_millis(50));\n"
            "    sleep(Duration::from_millis(10)); // INVARIANT: exercises retry window\n"
            "    // INVARIANT: asserts short wait panics on live pid\n"
            "    support::wait_until(\n"
            "        \"never\",\n"
            "        Duration::from_millis(50),\n"
            "        || false,\n"
            "    );\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 0, res.stderr)

        self.write(
            "tests/no_reason.rs",
            "fn a() {\n"
            "    // INVARIANT:\n"
            "    std::thread::sleep(Duration::from_millis(50));\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 1)
        self.assertIn("tests/no_reason.rs:3: raw sleep", res.stderr)

    def test_flags_short_wait_poll_and_loop_deadlines_under_five_seconds(self):
        self.write(
            "tests/short.rs",
            "fn a() {\n"
            "    support::wait_for(\"ready\", Duration::from_millis(4999), || Ok(()));\n"
            "    support::poll_until(\"done\", Duration::from_secs(4), || true);\n"
            "    let deadline = Instant::now() + Duration::from_secs(2);\n"
            "    while started.elapsed() < Duration::from_millis(500) {}\n"
            "    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(3), || 1);\n"
            "    let _ = rx.recv_timeout(Duration::from_millis(250));\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 1)
        lines = res.stderr.strip().splitlines()
        self.assertEqual(len(lines), 6, res.stderr)
        for expected_line in ("2:", "3:", "4:", "5:", "6:", "7:"):
            self.assertTrue(
                any(f"tests/short.rs:{expected_line}" in line for line in lines),
                res.stderr,
            )

    def test_allows_five_seconds_or_more_holds_for_comments_and_strings(self):
        self.write(
            "tests/clean.rs",
            "fn a() {\n"
            "    // std::thread::sleep(Duration::from_millis(10));\n"
            "    let cmd = \"sleep(10); Duration::from_secs(1)\";\n"
            "    support::wait_for(\"ready\", Duration::from_secs(5), || Ok(()));\n"
            "    support::wait_until(\"ready\", Duration::from_millis(5000), || {\n"
            "        started.elapsed() >= Duration::from_millis(300)\n"
            "    });\n"
            "    support::holds_for(\"stays quiet\", Duration::from_secs(2), || true);\n"
            "    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(10), || 1);\n"
            "}\n",
        )
        res = self.run_lint()
        self.assertEqual(res.returncode, 0, res.stderr)

    def test_allowlist_ratchet_blocks_growth_and_requires_shrinking(self):
        self.write(
            "tests/legacy.rs",
            "fn a() {\n"
            "    std::thread::sleep(Duration::from_millis(10));\n"
            "}\n",
        )
        self.allowlist.write_text("tests/legacy.rs\t1\n", encoding="utf-8")
        self.assertEqual(self.run_lint().returncode, 0)

        self.write(
            "tests/legacy.rs",
            "fn a() {\n"
            "    std::thread::sleep(Duration::from_millis(10));\n"
            "    std::thread::sleep(Duration::from_millis(20));\n"
            "}\n",
        )
        grew = self.run_lint()
        self.assertEqual(grew.returncode, 1)
        self.assertIn("2 test-deadline violation(s), 1 allowed", grew.stderr)

        self.write("tests/legacy.rs", "fn a() {}\n")
        shrunk = self.run_lint()
        self.assertEqual(shrunk.returncode, 0, shrunk.stderr)
        self.assertIn("improved: tests/legacy.rs: 0 test-deadline violation(s), ceiling 1", shrunk.stdout)

    def test_tighten_lowers_and_removes_rows_without_raising(self):
        self.write(
            "tests/a.rs",
            "fn a() {\n    std::thread::sleep(Duration::from_millis(10));\n}\n",
        )
        self.write("tests/b.rs", "fn b() {}\n")
        self.write(
            "tests/c.rs",
            "fn c() {\n"
            "    std::thread::sleep(Duration::from_millis(10));\n"
            "    std::thread::sleep(Duration::from_millis(20));\n"
            "}\n",
        )
        self.allowlist.write_text(
            "# header\n"
            "other/outside.rs\t3\n"
            "tests/a.rs\t3\n"
            "tests/b.rs\t2\n"
            "tests/c.rs\t1\n",
            encoding="utf-8",
        )
        res = self.run_lint("--tighten")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertEqual(
            self.allowlist.read_text(encoding="utf-8"),
            "# header\n"
            "other/outside.rs\t3\n"
            "tests/a.rs\t1\n"
            "tests/c.rs\t1\n",
        )


if __name__ == "__main__":
    unittest.main()
