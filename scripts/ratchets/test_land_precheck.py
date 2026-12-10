from pathlib import Path
import contextlib
import os
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock


SCRIPTS = Path(__file__).resolve().parents[1]
REPO = SCRIPTS.parent
TIER1 = runpy.run_path(str(SCRIPTS / "land-tier1.py"))
LAUNCH = 'fn launch() {\n    std::process::Command::new("dashboard");\n}\n'
ADAPTER = "src/process/fixture_terminal.rs"
COUNTS = "scripts/ratchets/restricted-apis.tsv"
BASE_POLICY_RATCHET = '''"""The fixture base's process-launch ratchet, run by Tier 1 when the base has no tools/gate-checks."""
import pathlib
import sys

RESTRICTED_APIS = {"process": ("Command::new", {})}


def main(root):
    root = pathlib.Path(root)
    pattern, allowed = RESTRICTED_APIS["process"]
    counts = {}
    for line in (root / "scripts/ratchets/restricted-apis.tsv").read_text().splitlines():
        if line:
            api, path, count = line.split("\\t")
            counts[(api, path)] = int(count)
    failed = 0
    for source in sorted(root.glob("src/**/*.rs")):
        path = source.relative_to(root).as_posix()
        hits = [n for n, text in enumerate(source.read_text().splitlines(), 1) if pattern in text]
        baseline = counts.get(("process", path), 0)
        if path not in allowed and len(hits) > baseline:
            print(f"FAILED: {path}:{hits[-1]}: process count {len(hits)}, baseline {baseline}")
            failed += 1
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[2]))
'''


class LandingPolicy(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.git("init", "-q", "-b", "candidate")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.org")
        self.write("scripts/ratchets.py", BASE_POLICY_RATCHET)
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


class GateChecksBuild(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.cache = Path(self.dir.name) / "cache"
        checkout = Path(self.dir.name) / "checkout"
        shutil.copytree(REPO / "tools" / "gate-checks", checkout / "tools" / "gate-checks",
                        ignore=shutil.ignore_patterns("target"))
        shutil.copy(REPO / "rust-toolchain.toml", checkout / "rust-toolchain.toml")
        self.tool = checkout / "tools" / "gate-checks"
        self.main = self.tool / "src" / "main.rs"
        self.source = self.main.read_text(encoding="utf-8")
        self.assertIn('"usage: gate-checks ', self.source)

    def variant(self, marker, when=None):
        self.main.write_text(self.source.replace('"usage: gate-checks ', f'"usage: gate-checks-{marker} '),
                             encoding="utf-8")
        if when is not None:
            for path in self.tool.parent.parent.rglob("*"):
                os.utime(path, (when, when))

    def usage(self):
        binary = TIER1["gate_checks_binary"](self.tool, self.cache)
        return subprocess.run([str(binary)], capture_output=True, text=True).stderr

    def test_an_older_tree_runs_its_own_code_and_stale_keys_are_pruned(self):
        hostile = {"RUSTC_WRAPPER": "/usr/bin/false", "RUSTFLAGS": "--no-such-flag", "CARGO_TARGET_DIR": "/dev/null"}
        self.variant("first")
        with unittest.mock.patch.dict(os.environ, hostile), contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
            self.assertIn("usage: gate-checks-first ", self.usage())
            first = TIER1["gate_checks_binary"](self.tool, self.cache).parent
            self.assertEqual(sorted(p.name for p in first.iterdir()), ["build.lock", "gate-checks"])
            stale, fresh = self.cache / ("0" * 20), self.cache / ("1" * 20)
            stale.mkdir()
            fresh.mkdir()
            os.utime(stale, (time.time() - 7200, time.time() - 7200))
            self.variant("second", 946684800)
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
            self.assertIn("usage: gate-checks-second ", self.usage())
        self.assertFalse(stale.exists())
        self.assertTrue(fresh.exists() and first.exists())
        second = TIER1["gate_checks_binary"](self.tool, self.cache).parent
        self.assertEqual(sorted(p.name for p in second.iterdir()), ["build.lock", "gate-checks"])
        self.assertEqual(sorted(p.name for p in self.cache.rglob("target")), [])

    def test_the_build_env_drops_ad_hoc_cargo_settings(self):
        given = {"PATH": "/bin", "CARGO_HOME": "/h", "CARGO_BUILD_JOBS": "6", "CARGO_BUILD_TARGET_DIR": "t",
                 "CARGO_BUILD_RUSTC_WRAPPER": "sccache", "RUSTC_WRAPPER": "sccache", "RUSTC_WORKSPACE_WRAPPER": "w",
                 "RUSTFLAGS": "-Cx", "CARGO_ENCODED_RUSTFLAGS": "x", "CARGO_PROFILE_RELEASE_LTO": "true",
                 "CARGO_TARGET_DIR": "t", "RUSTUP_TOOLCHAIN": "nightly", "CARGO_INCREMENTAL": "1",
                 "SDKROOT": "/sdk", "CPATH": "/a:/usr/local/include", "LIBRARY_PATH": "/b:/usr/local/lib"}
        self.assertEqual(TIER1["gate_checks_build_env"](given),
                         {"PATH": "/bin", "CARGO_HOME": "/h", "CARGO_BUILD_JOBS": "6", "CPATH": "/a", "LIBRARY_PATH": "/b"})

    def build_step(self, timeout):
        code = ("import runpy, sys\nfrom pathlib import Path\ntier1 = runpy.run_path(sys.argv[1])\n"
                "tier1['build_gate_checks'](Path(sys.argv[2]), Path(sys.argv[3]), float(sys.argv[4]))\n")
        return subprocess.Popen([sys.executable, "-I", "-B", "-c", code, str(SCRIPTS / "land-tier1.py"),
                                 str(self.tool), str(self.cache), str(timeout)],
                                start_new_session=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def cargo_for(self, target):
        found = subprocess.run(["pgrep", "-f", str(target)], capture_output=True, text=True)
        return found.stdout.split()

    def assert_no_cargo_for(self, target):
        give_up = time.monotonic() + 1.5
        while self.cargo_for(target) and time.monotonic() < give_up:
            time.sleep(0.1)
        self.assertEqual(self.cargo_for(target), [])

    def test_a_build_past_its_deadline_stops_its_group_and_leaves_no_cargo(self):
        self.variant("slow")
        target = TIER1["gate_checks_binary"](self.tool, self.cache).parent / "target"
        step = self.build_step(0.5)
        _, err = step.communicate(timeout=120)
        self.assertEqual(step.returncode, -signal.SIGKILL, err)
        self.assertIn("land-gate: building tools/gate-checks passed its deadline; stopping the gate", err)
        self.assertFalse(TIER1["gate_checks_binary"](self.tool, self.cache).exists())
        self.assert_no_cargo_for(target)

    def test_killing_the_build_step_group_mid_build_leaves_no_cargo(self):
        self.variant("killed")
        target = TIER1["gate_checks_binary"](self.tool, self.cache).parent / "target"
        step = self.build_step(600)
        give_up = time.monotonic() + 120
        while not self.cargo_for(target) and time.monotonic() < give_up and step.poll() is None:
            time.sleep(0.05)
        self.assertTrue(self.cargo_for(target), "cargo never started")
        os.killpg(step.pid, signal.SIGKILL)
        step.wait(timeout=60)
        self.assert_no_cargo_for(target)
        step.communicate(timeout=120)
        self.assertFalse(TIER1["gate_checks_binary"](self.tool, self.cache).exists())

    def test_reuse_waits_for_the_build_lock_and_a_lock_wait_respects_the_deadline(self):
        import fcntl
        self.variant("shared")
        with contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
        with open(self.cache / "build.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            reuse = self.build_step(600)
            time.sleep(1)
            self.assertIsNone(reuse.poll())
            late = self.build_step(0.5)
            _, err = late.communicate(timeout=60)
            self.assertEqual(late.returncode, -signal.SIGKILL, err)
            self.assertIn("waited past its deadline for the build lock", err)
            self.assertIsNone(reuse.poll())
        reuse.communicate(timeout=60)
        self.assertEqual(reuse.returncode, 0)

    def test_a_build_holds_only_its_own_key(self):
        import fcntl
        self.variant("ready")
        with contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
        ready = TIER1["gate_checks_binary"](self.tool, self.cache)
        self.variant("building")
        building = TIER1["gate_checks_binary"](self.tool, self.cache).parent
        building.mkdir()
        with open(building / "build.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            late = self.build_step(0.5)
            _, err = late.communicate(timeout=60)
            self.assertEqual(late.returncode, -signal.SIGKILL, err)
            self.assertIn("waited past its deadline for the build lock", err)
            self.variant("ready")
            reuse = self.build_step(600)
            _, err = reuse.communicate(timeout=60)
            self.assertEqual(reuse.returncode, 0, err)
            self.assertTrue(ready.is_file())


if __name__ == "__main__":
    unittest.main()
