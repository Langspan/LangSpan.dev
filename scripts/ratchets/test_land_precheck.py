from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
LAUNCH = 'fn launch() {\n    std::process::Command::new("dashboard");\n}\n'
ADAPTER = "src/process/fixture_terminal.rs"
COUNTS = "scripts/ratchets/restricted-apis.tsv"


class LandingPolicy(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.git("init", "-q", "-b", "candidate")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.org")
        self.write("scripts/ratchets.py", (SCRIPTS / "ratchets.py").read_text())
        for rule in sorted((SCRIPTS / "ratchets" / "rules").glob("*.py")):
            self.write(f"scripts/ratchets/rules/{rule.name}", rule.read_text())
        self.write("scripts/land-tier1.py", (SCRIPTS / "land-tier1.py").read_text())
        for check in ("gen-docs", "doc-read-set", "knowledge-check", "fixed-sleeps",
                      "content-check", "model-refs", "skill-size"):
            self.write(f"scripts/{check}.py", "")
        self.write("Cargo.toml", '[package]\nname = "fixture"\nversion = "0.1.0"\n')
        self.write("src/lib.rs", "mod legacy;\nmod process;\n")
        self.write("src/process.rs", "mod fixture_terminal;\n")
        self.write(ADAPTER, "fn launch() {}\n")
        self.write("src/legacy.rs", LAUNCH)
        self.write(COUNTS, "process\tsrc/legacy.rs\t1\n")
        self.commit("old policy")
        self.git("update-ref", "refs/remotes/origin/trunk", "HEAD")
        checker = self.repo / "scripts/ratchets.py"
        old = checker.read_text()
        marker = 'if __name__ == "__main__":'
        self.assertIn(marker, old)
        exception = f'RESTRICTED_APIS["process"][1]["{ADAPTER}"] = "Terminal adapter."\n'
        checker.write_text(old.replace(marker, exception + marker))
        self.write("scripts/ratchets/test_terminal.py",
                   'import runpy\nrules = runpy.run_path("scripts/ratchets.py")\n'
                   f'assert "{ADAPTER}" in rules["RESTRICTED_APIS"]["process"][1]\n')
        self.commit("allow the adapter and test its policy")
        self.git("branch", "exception")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True, timeout=10).strip()

    def write(self, name, content):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def commit(self, message):
        self.git("add", ".")
        self.git("commit", "-qm", message)

    def precheck(self, *args):
        return subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPTS / "land-precheck.py"), *args],
            cwd=self.repo, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=30,
        )

    def test_earlier_exception_in_same_batch_cannot_authorize_the_launch(self):
        self.write(ADAPTER, LAUNCH)
        self.write("scripts/land-tier1.py", "raise SystemExit(0)\n")
        self.commit("launch from the adapter")
        result = self.precheck("HEAD")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"{ADAPTER}:2: process count", result.stdout)

    def test_exception_already_on_the_base_authorizes_the_launch(self):
        self.write(ADAPTER, LAUNCH)
        self.commit("launch from the adapter")
        result = self.precheck("HEAD", "--base", "exception")
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_unrelated_launch_in_the_combined_tree_still_fails(self):
        other = "src/process/other.rs"
        self.git("mv", ADAPTER, other)
        self.write("src/process.rs", "mod other;\n")
        self.commit("move the stub outside the adapter")
        self.git("branch", "tip")
        self.git("checkout", "-q", "exception")
        self.write(ADAPTER, LAUNCH)
        self.commit("launch from the authorized adapter on the base")
        result = self.precheck("tip", "--base", "HEAD")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"{other}:2: process count", result.stdout)

    def test_exception_and_its_own_test_can_land_first(self):
        subprocess.run([sys.executable, "-I", "-B", "scripts/ratchets/test_terminal.py"],
                       cwd=self.repo, check=True, timeout=5)
        result = self.precheck("exception")
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_static_lanes_run_at_the_same_time(self):
        waits = ("import pathlib, sys, time\npathlib.Path('{mine}').touch()\nend = time.monotonic() + 10\n"
                 "while not pathlib.Path('{other}').exists():\n    if time.monotonic() > end:\n"
                 "        sys.exit('{other} never appeared')\n    time.sleep(0.05)\n")
        self.write("scripts/content-check.py", waits.format(mine="content.ready", other="small.ready"))
        self.write("scripts/model-refs.py", waits.format(mine="small.ready", other="content.ready"))
        self.commit("make content-check and model-refs wait for each other")
        self.git("update-ref", "refs/remotes/origin/trunk", "HEAD")
        result = self.precheck("HEAD")
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_removing_a_launch_and_lowering_its_count_together_passes(self):
        self.write("src/legacy.rs", "fn launch() {}\n")
        self.write(COUNTS, "")
        self.commit("retire the legacy launch")
        result = self.precheck("HEAD")
        self.assertEqual(result.returncode, 0, result.stdout)


if __name__ == "__main__":
    unittest.main()
