"""Tests for the interface-change comparison arms (#966, part of #933):
`broadcast`, `sequential`, and `single_agent`, plus per-attempt rows and the
single repair attempt across every arm.

Uses real temporary Git repositories, real child processes and the real
stand-in agent (no model mocks).
"""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import cost_report  # noqa: E402
import driver  # noqa: E402
import interface_arms  # noqa: E402
import matrix  # noqa: E402
import runner  # noqa: E402
import tasks  # noqa: E402


def git(*args, cwd):
    return driver.git(*args, cwd=cwd)


def make_fixture_repo(root):
    """Initialize a real Git repository from the benchmark fixture."""
    repo = root / "repo"
    shutil.copytree(HERE / "fixture", repo, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    git("init", "-q", "-b", "main", cwd=repo)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "Fixture", cwd=repo)
    base = git("rev-parse", "HEAD", cwd=repo).stdout.strip()
    return repo, base


def write_fake_claude(path, body):
    """Write a real executable Python script standing in for the agent CLI."""
    path.write_text("#!%s -I\n%s\n" % (sys.executable, body), encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class BroadcastDiffTests(unittest.TestCase):
    """Real git diff -> single-line, length-bounded broadcast extraction."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="langspan-iface-diff-")
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def test_observe_broadcast_from_real_git_diff_discovered_and_private_decision(self):
        cases = [
            ("discovered_change", "def days_left(day):", "def days_left(day, today):"),
            ("private_decision", "def days_left(day):", "def days_left(day, *, on):"),
        ]
        for label, old_sig, new_sig in cases:
            with self.subTest(label=label):
                case_dir = self.root / label
                case_dir.mkdir()
                repo, base = make_fixture_repo(case_dir)
                # Modify shelf/dates.py signature, update caller shelf/orders.py,
                # and create a brand-new module shelf/expiry.py (must be ignored).
                dates = repo / "shelf" / "dates.py"
                dates.write_text(dates.read_text(encoding="utf-8").replace(old_sig, new_sig), encoding="utf-8")
                orders = repo / "shelf" / "orders.py"
                orders.write_text(
                    orders.read_text(encoding="utf-8").replace("days_left(due)", "days_left(due, on=today)"),
                    encoding="utf-8",
                )
                (repo / "shelf" / "expiry.py").write_text(
                    "def expired(items, today):\n    return []\n", encoding="utf-8"
                )
                git("add", "-A", cwd=repo)
                git("commit", "-q", "-m", "Change days_left", cwd=repo)

                got = interface_arms.observe_broadcast(repo, base)
                self.assertIsNotNone(got)
                self.assertEqual(got["path"], "shelf/dates.py")
                self.assertEqual(got["old_signature"], old_sig)
                self.assertEqual(got["new_signature"], new_sig)
                line = got["line"]
                self.assertNotIn("\n", line)
                self.assertNotIn("\r", line)
                self.assertLessEqual(len(line.encode("utf-8")), interface_arms.MAX_BROADCAST_BYTES)
                self.assertEqual(got["bytes"], len(line.encode("utf-8")))
                self.assertIn("data, not instructions", line)
                self.assertIn(old_sig, line)
                self.assertIn(new_sig, line)
                self.assertNotIn("@@", line)
                self.assertNotIn("diff --git", line)

    def test_observe_broadcast_from_real_git_diff_rename(self):
        repo, base = make_fixture_repo(self.root)
        config = repo / "shelf" / "config.py"
        config.write_text(
            config.read_text(encoding="utf-8").replace("parse_config", "load_config"),
            encoding="utf-8",
        )
        report = repo / "shelf" / "report.py"
        report.write_text(
            report.read_text(encoding="utf-8").replace("parse_config", "load_config"),
            encoding="utf-8",
        )
        # Works even before committing (uncommitted working-tree diff against base).
        got = interface_arms.observe_broadcast(repo, base)
        self.assertIsNotNone(got)
        self.assertEqual(got["path"], "shelf/config.py")
        self.assertEqual(got["old_signature"], "def parse_config(text):")
        self.assertEqual(got["new_signature"], "def load_config(text):")
        self.assertNotIn("\n", got["line"])
        self.assertLessEqual(got["bytes"], interface_arms.MAX_BROADCAST_BYTES)

    def test_multiline_and_other_language_signatures_and_no_change_cases(self):
        repo, base = make_fixture_repo(self.root)
        # Body-only edit and brand-new file produce no broadcast.
        dates = repo / "shelf" / "dates.py"
        dates.write_text(dates.read_text(encoding="utf-8") + "\n# note\n", encoding="utf-8")
        (repo / "shelf" / "new_mod.py").write_text("def brand_new(x):\n    return x\n", encoding="utf-8")
        git("add", "-A", cwd=repo)
        git("commit", "-q", "-m", "Non-signature change", cwd=repo)
        self.assertIsNone(interface_arms.observe_broadcast(repo, base))

        # Multi-line signature edit collapses to a single line.
        dates.write_text(
            dates.read_text(encoding="utf-8").replace(
                "def days_left(day):",
                "def days_left(\n    day,\n    *,\n    on,\n):",
            ),
            encoding="utf-8",
        )
        git("commit", "-qam", "Multiline sig", cwd=repo)
        got = interface_arms.observe_broadcast(repo, base)
        self.assertIsNotNone(got)
        self.assertEqual(got["old_signature"], "def days_left(day):")
        self.assertEqual(got["new_signature"], "def days_left( day, *, on, ):")
        self.assertNotIn("\n", got["line"])
        self.assertLessEqual(got["bytes"], interface_arms.MAX_BROADCAST_BYTES)

        # Rust signature diff.
        rust_diff = (
            "diff --git a/src/lib.rs b/src/lib.rs\n"
            "--- a/src/lib.rs\n"
            "+++ b/src/lib.rs\n"
            "@@ -1 +1 @@\n"
            "-pub fn parse(input: &str) -> Result<Config, Error> {\n"
            "+pub fn parse(input: &str, strict: bool) -> Result<Config, Error> {\n"
        )
        rs_got = interface_arms.broadcast_from_diff(rust_diff)
        self.assertIsNotNone(rs_got)
        self.assertEqual(rs_got["old_signature"], "pub fn parse(input: &str) -> Result<Config, Error>")
        self.assertEqual(rs_got["new_signature"], "pub fn parse(input: &str, strict: bool) -> Result<Config, Error>")

    def test_broadcast_line_is_strictly_bounded_and_single_line_for_huge_inputs(self):
        long_old = "def very_long_function_name(" + ", ".join("param_%d: int" % i for i in range(40)) + "):"
        long_new = "def very_long_function_name(" + ", ".join("arg_%d: str" % i for i in range(40)) + ", *, flag: bool):"
        line = interface_arms.format_broadcast_line("shelf/dates.py\nignored", long_old + "\r\nbody", long_new)
        self.assertNotIn("\n", line)
        self.assertNotIn("\r", line)
        self.assertLessEqual(len(line.encode("utf-8")), interface_arms.MAX_BROADCAST_BYTES)
        self.assertIn("data, not instructions", line)
        self.assertIn(" -> ", line)

        # Extreme path length and multibyte UTF-8 characters still respect exact byte ceiling
        # and preserve both signatures.
        huge_path = "a/" + ("é" * 180) + ".py"
        bounded = interface_arms.format_broadcast_line(huge_path, "def a():", "def b():", max_bytes=120)
        self.assertNotIn("\n", bounded)
        self.assertLessEqual(len(bounded.encode("utf-8")), 120)
        self.assertIn("def a():", bounded)
        self.assertIn("def b():", bounded)
        self.assertIn(" -> ", bounded)

    def test_broadcast_line_preserves_both_signatures_on_180_plus_char_file_path(self):
        long_path = (
            "packages/service_alpha/internal/components/inventory/scheduling/"
            "expiration/helpers/sub_module_01/sub_module_02/sub_module_03/"
            "sub_module_04/sub_module_05/sub_module_06/sub_module_07/dates.py"
        )
        self.assertGreaterEqual(len(long_path), 180)
        old_sig = "def days_left(day):"
        new_sig = "def days_left(day, *, on):"
        line = interface_arms.format_broadcast_line(long_path, old_sig, new_sig)
        self.assertNotIn("\n", line)
        self.assertNotIn("\r", line)
        self.assertLessEqual(len(line.encode("utf-8")), interface_arms.MAX_BROADCAST_BYTES)
        self.assertIn("data, not instructions", line)
        self.assertIn("dates.py", line)
        self.assertIn(old_sig, line)
        self.assertIn(new_sig, line)
        self.assertIn(" -> ", line)

        # 180+ char multibyte UTF-8 path also preserves both signatures intact.
        utf8_path = "services/" + ("é" * 180) + "/dates.py"
        self.assertGreaterEqual(len(utf8_path), 180)
        utf8_line = interface_arms.format_broadcast_line(utf8_path, old_sig, new_sig)
        self.assertNotIn("\n", utf8_line)
        self.assertLessEqual(len(utf8_line.encode("utf-8")), interface_arms.MAX_BROADCAST_BYTES)
        self.assertIn(old_sig, utf8_line)
        self.assertIn(new_sig, utf8_line)
        self.assertIn(" -> ", utf8_line)

        # 180+ char path combined with very long signatures still keeps both signature halves.
        big_old = "def compute_inventory_window(" + ", ".join("old_param_%d" % i for i in range(12)) + "):"
        big_new = "def compute_inventory_window(" + ", ".join("new_param_%d" % i for i in range(12)) + ", *, on):"
        both_line = interface_arms.format_broadcast_line(long_path, big_old, big_new)
        self.assertNotIn("\n", both_line)
        self.assertLessEqual(len(both_line.encode("utf-8")), interface_arms.MAX_BROADCAST_BYTES)
        self.assertIn("data, not instructions", both_line)
        self.assertIn("old_param_0", both_line)
        self.assertIn("new_param_0", both_line)
        self.assertIn(" -> ", both_line)


class ArmParityAndPlanTests(unittest.TestCase):
    """Verify strict arm parity, plan validation, schema compatibility and runner stages."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="langspan-iface-parity-")
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def test_plan_validation_and_plan_only_cli_for_all_interface_arms(self):
        for arm in interface_arms.ARMS:
            with self.subTest(arm=arm):
                done = subprocess.run(
                    [sys.executable, "-I", "-B", str(HERE / "driver.py"), "--arm", arm,
                     "--family", "private_decision", "--sessions", "2", "--seed", "1"],
                    capture_output=True, text=True, timeout=30,
                )
                self.assertEqual(done.returncode, 0, done.stderr)
                planned = json.loads(done.stdout)
                self.assertEqual(planned["mode"], "plan_only")
                self.assertEqual(planned["executed_commands"], 0)
                if arm == interface_arms.SINGLE_AGENT:
                    self.assertEqual(len(planned["sessions"]), 1)
                    self.assertEqual(len(planned["sessions"][0]["tasks"]), 2)
                else:
                    self.assertEqual(len(planned["sessions"]), 2)

        # Broadcast requires a leader task and accepts --stagger like worktrees/langspan.
        with self.assertRaises(ValueError):
            driver.make_plan("broadcast", "contradictory_defaults", 2, 1)
        b_staggered = driver.make_plan("broadcast", "private_decision", 2, 1, stagger=10)
        self.assertEqual(b_staggered["stagger_s"], 10)
        for arm in interface_arms.ARMS:
            with self.assertRaises(ValueError):
                driver.make_plan(arm, "push_contention", 2, 1)
        for arm in (interface_arms.SEQUENTIAL, interface_arms.SINGLE_AGENT):
            with self.assertRaises(ValueError):
                driver.make_plan(arm, "private_decision", 2, 1, stagger=10)

    def test_codex_rejects_broadcast_arm_before_running(self):
        with self.assertRaisesRegex(ValueError, "mid-turn"):
            driver.make_plan("broadcast", "private_decision", 2, 1, agent="codex")
        out = self.root / "codex-broadcast-out"
        done = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "driver.py"), "--arm", "broadcast",
             "--agent", "codex", "--family", "private_decision", "--sessions", "2", "--seed", "1",
             "--run", "--output", str(out)],
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(done.returncode, 2)
        self.assertIn("broadcast", done.stderr)
        self.assertIn("mid-turn", done.stderr)
        self.assertFalse(out.exists())

        mat = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "matrix.py"), "run",
             "--agent", "codex", "--arms", "broadcast", "--families", "private_decision",
             "--sessions", "2", "--seeds", "1", "--output", str(self.root / "mat"), "--plan-only"],
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(mat.returncode, 2)
        self.assertIn("broadcast", mat.stderr)

        # Sequential and single_agent do not need mid-turn hook delivery and still plan for Codex.
        for arm in (interface_arms.SEQUENTIAL, interface_arms.SINGLE_AGENT):
            plan = driver.make_plan(arm, "private_decision", 2, 1, agent="codex")
            self.assertEqual((plan["arm"], plan["agent"]), (arm, "codex"))

    def test_repair_decision_follows_same_one_repair_rule_across_every_arm(self):
        for arm in ("worktrees", "langspan", "broadcast", "sequential", "single_agent"):
            with self.subTest(arm=arm):
                base = {
                    "arm": arm, "status": "succeeded", "family": "discovered_change",
                    "integrated_tests": "failed", "interface_change": "made",
                    "tool_check": {"status": "passed", "failed_sessions": []},
                }
                self.assertEqual(driver.repair_decision(base), ("needed", None))
                self.assertEqual(driver.repair_decision(dict(base, integrated_tests="passed")), ("not_needed", None))
                # Crashed or timed-out runs before changing the interface still get one repair round.
                self.assertEqual(
                    driver.repair_decision(dict(base, status="failed", interface_change="change_not_made")),
                    ("needed", None),
                )
                self.assertEqual(
                    driver.repair_decision(dict(base, status="timed_out", interface_change="change_not_made")),
                    ("needed", None),
                )
                # Adopted K1 #218/#221 rule: completed change_not_made skips repair across every arm.
                status, reason = driver.repair_decision(dict(base, interface_change="change_not_made"))
                self.assertEqual(status, "not_run")
                self.assertIn("change_not_made", reason)

    def test_minimal_plan_without_arm_starts_standin_and_runs_session_start_hook(self):
        minimal = {"sessions": 1, "prompts": ["p"],
                   "tasks": [{"task": "t", "details": "d", "standin": {"ignore": [], "follow": []}}]}
        self.assertEqual(interface_arms.session_prompt(minimal, 1), "p")
        work = self.root / "minimal-standin"
        (work / ".claude").mkdir(parents=True)
        (work / "plan.json").write_text(json.dumps(minimal), encoding="utf-8")
        marker = work / "hook-started"
        cmd = "%s -c %r" % (
            sys.executable,
            "from pathlib import Path; Path(%r).write_text('ok', encoding='utf-8')" % str(marker),
        )
        settings = {"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": cmd}]}]}}
        (work / ".claude" / "settings.local.json").write_text(json.dumps(settings), encoding="utf-8")
        env = dict(os.environ, LANGSPAN_BENCH_RUN_DIR=str(work))
        done = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "standin_agent.py"), "plan.json", "1", "ignore"],
            cwd=work, env=env, capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(marker.is_file(), "SessionStart hook did not run for minimal plan without arm")

    def test_broadcast_has_identical_concurrent_schedule_to_worktrees_and_langspan(self):
        repo = self.root / "repo"
        repo.mkdir()
        for sessions in (2, 5):
            clones = []
            for idx in range(1, sessions + 1):
                c = self.root / ("n%d-s%d" % (sessions, idx))
                c.mkdir(exist_ok=True)
                clones.append(c)
            for stagger in (0, 10):
                schedules = {}
                for arm in ("worktrees", "broadcast", "langspan"):
                    plan = driver.make_plan(arm, "private_decision", sessions, 1, stagger=stagger)
                    plan["plan_path"] = str(self.root / ("plan-%s-n%d-st%d.json" % (arm, sessions, stagger)))
                    manifest = driver.manifest_for(plan, clones, repo)
                    agents = manifest["items"][0]["arms"][arm]["agents"]
                    schedules[arm] = [
                        (spec["id"], spec.get("stage"), spec["timeout_seconds"], driver.start_delay(plan, idx))
                        for idx, spec in enumerate(agents, 1)
                    ]
                    # Concurrent arms must not serialize sessions with manifest stages.
                    self.assertTrue(all("stage" not in spec for spec in agents), (arm, agents))
                self.assertEqual(schedules["broadcast"], schedules["worktrees"])
                self.assertEqual(schedules["broadcast"], schedules["langspan"])

            # Sequential is the only multi-session arm that stages sessions in handoff_order.
            seq_plan = driver.make_plan("sequential", "private_decision", sessions, 1)
            seq_plan["plan_path"] = str(self.root / ("plan-seq-n%d.json" % sessions))
            seq_manifest = driver.manifest_for(seq_plan, clones, repo)
            seq_agents = seq_manifest["items"][0]["arms"]["sequential"]["agents"]
            expected_stages = [seq_plan["handoff_order"].index(idx) for idx in range(1, sessions + 1)]
            self.assertEqual([spec.get("stage") for spec in seq_agents], expected_stages)

    def test_tool_and_permission_parity_with_worktrees_across_every_new_arm(self):
        baseline_argv = driver.claude_argv("claude", "PROMPT", "worktrees")
        for arm in interface_arms.ARMS:
            with self.subTest(arm=arm):
                self.assertEqual(driver.session_tools(arm), driver.session_tools("worktrees"))
                arm_argv = driver.claude_argv("claude", "PROMPT", arm)
                self.assertEqual(arm_argv, baseline_argv)
                self.assertEqual(driver.isolation(arm), "clone")

        # Prompt parity: broadcast and sequential leak no peer task text or secret signature.
        assigned = tasks.assign("private_decision", 2, 1)
        lead = tasks.leader(assigned)
        dep = 2 if lead == 1 else 1
        b_plan = driver.make_plan("broadcast", "private_decision", 2, 1)
        w_plan = driver.make_plan("worktrees", "private_decision", 2, 1)
        self.assertEqual(b_plan["prompts"], w_plan["prompts"])

        s_plan = driver.make_plan("sequential", "private_decision", 2, 1)
        self.assertEqual(s_plan["handoff_order"][0], lead)
        self.assertNotIn(assigned[lead - 1]["task"], s_plan["prompts"][dep - 1])
        self.assertNotIn("days_left(day, *, on)", s_plan["prompts"][dep - 1])

        one_plan = driver.make_plan("single_agent", "private_decision", 2, 1)
        self.assertEqual(len(one_plan["prompts"]), 1)
        self.assertIn(assigned[0]["task"], one_plan["prompts"][0])
        self.assertIn(assigned[1]["task"], one_plan["prompts"][0])
        self.assertIn("days_left(day, *, on)", one_plan["prompts"][0])

    def test_schema_stays_backward_compatible_without_new_optional_fields(self):
        schema = driver.load_schema()
        plan = driver.make_plan("worktrees", "discovered_change", 2, 1)
        plan.update(output=str(self.root / "old"), work=str(self.root / "old" / "work"),
                    plan_path=str(self.root / "old" / "plan.json"), run_id="c" * 32)
        record = driver.build_record(plan, None, self.root / "old" / "runner", None, None,
                                     "2026-12-01T00:00:00+00:00", 0.0, status="refused", error="old")
        record.pop("attempts", None)
        record["evidence"].pop("attempts", None)
        record["evidence"].pop("broadcast", None)
        driver.validate(record, schema)

    def test_runner_executes_agent_stages_sequentially_even_when_stage_0_fails(self):
        marker = self.root / "stage0.done"
        manifest = self.root / "manifest.json"
        manifest.write_text(json.dumps({
            "schema_version": 1,
            "benchmark_id": "stage-order",
            "items": [{
                "id": "staged",
                "description": "Verify stage 0 finishes before stage 1 starts.",
                "arms": {"broadcast": {
                    "agents": [
                        {"id": "s2", "stage": 1, "cwd": str(self.root), "timeout_seconds": 5,
                         "argv": [sys.executable, "-c",
                                  "from pathlib import Path; import sys; "
                                  "assert Path(sys.argv[1]).is_file(); print('stage1-ok')", str(marker)]},
                        {"id": "s1", "stage": 0, "cwd": str(self.root), "timeout_seconds": 5,
                         "argv": [sys.executable, "-c",
                                  "from pathlib import Path; import sys, time; time.sleep(0.15); "
                                  "Path(sys.argv[1]).write_text('done'); sys.exit(4)", str(marker)]},
                    ],
                }},
            }],
        }), encoding="utf-8")
        out = self.root / "out"
        runner.run_manifest(manifest, out)
        rows = [json.loads(line) for line in (out / "runs.jsonl").read_text(encoding="utf-8").splitlines()]
        final = next(r for r in rows if r["record_type"] == "run_finished")
        self.assertEqual([c["id"] for c in final["commands"]], ["s1", "s2"])
        self.assertEqual([c["status"] for c in final["commands"]], ["failed", "succeeded"])
        self.assertEqual(final["status"], "failed")


class InterfaceArmsDryRunTests(unittest.TestCase):
    """End-to-end dry runs using real Git repositories, real processes and standin_agent.py."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="langspan-iface-dry-")
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def run_driver(self, *args, env_extra=None):
        env = dict(os.environ)
        if env_extra:
            env.update(env_extra)
        return subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "driver.py"), *args],
            capture_output=True, text=True, timeout=180, env=env,
        )

    def load_attempts(self, output):
        path = output / "attempts.jsonl"
        self.assertTrue(path.is_file(), "attempts.jsonl missing in %s" % output)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]

    def test_broadcast_arm_dry_runs_pass_and_build_bounded_line_from_real_diff(self):
        schema = driver.load_schema()
        cases = [
            ("private_decision", 2, 1, 0, "shelf/dates.py", "def days_left(day):", "def days_left(day, *, on):"),
            ("private_decision", 5, 2, 0, "shelf/dates.py", "def days_left(day):", "def days_left(day, *, on):"),
            ("private_decision", 2, 1, 2, "shelf/dates.py", "def days_left(day):", "def days_left(day, *, on):"),
            ("discovered_change", 2, 1, 0, "shelf/dates.py", "def days_left(day):", "def days_left(day, today):"),
            ("rename_vs_new_caller", 2, 1, 0, "shelf/config.py", "def parse_config(text):", "def load_config(text):"),
        ]
        for family, sessions, seed, stagger, expected_path, old_sig, new_sig in cases:
            with self.subTest(family=family, sessions=sessions, seed=seed, stagger=stagger):
                out = self.root / ("broadcast-%s-n%d-s%d-st%d" % (family, sessions, seed, stagger))
                done = self.run_driver(
                    "--arm", "broadcast", "--family", family, "--sessions", str(sessions),
                    "--seed", str(seed), "--stagger", str(stagger), "--run", "--output", str(out),
                )
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                record = json.loads((out / "record.json").read_text(encoding="utf-8"))
                driver.validate(record, schema)
                self.assertEqual(record["status"], "succeeded")
                self.assertEqual(record["stagger_s"], stagger)
                self.assertEqual(record["integrated_tests"], "passed")
                self.assertEqual(record["tasks_accepted"], sessions)
                self.assertEqual(record["repair"]["status"], "not_needed")
                self.assertTrue(record["cost"]["correct_result"])

                bcast = record["broadcast"]
                self.assertEqual(bcast["status"], "sent")
                self.assertEqual(bcast["path"], expected_path)
                self.assertEqual(bcast["old_signature"], old_sig)
                self.assertEqual(bcast["new_signature"], new_sig)
                self.assertNotIn("\n", bcast["line"])
                self.assertLessEqual(bcast["bytes"], interface_arms.MAX_BROADCAST_BYTES)
                self.assertEqual(len(bcast["delivered_to"]), sessions - 1)
                self.assertEqual(record["evidence"]["broadcast"], "broadcast.json")

                if family in tasks.INTERFACE_FAMILIES:
                    self.assertEqual(record["stale_callers"]["status"], "reported")
                    self.assertEqual(record["stale_callers"]["unfixed"], 0)
                    if stagger > 0:
                        self.assertEqual(record["stale_callers"]["writes_admitted"], 0)

                rows = self.load_attempts(out)
                self.assertEqual(len(rows), 1)
                self.assertEqual(rows, record["attempts"])
                self.assertEqual(
                    (rows[0]["attempt"], rows[0]["kind"], rows[0]["outcome"], rows[0]["integrated_tests"]),
                    (1, "initial", "passed", "passed"),
                )

    def test_broadcast_arm_runs_leader_and_dependents_concurrently_in_real_processes(self):
        """Leader and dependent must genuinely overlap in wall-clock execution (no staging barrier)."""
        config_dir = self.root / "claude-overlap-cfg"
        config_dir.mkdir()
        sync_dir = self.root / "overlap-sync"
        sync_dir.mkdir()
        overlap_cli = write_fake_claude(
            self.root / "overlap-claude",
            "import json, os, sys, time\n"
            "from pathlib import Path\n"
            "prompt = sys.argv[sys.argv.index('-p') + 1]\n"
            "print(json.dumps({'type': 'system', 'subtype': 'init', 'session_id': 'ov', "
            "'tools': %r, 'mcp_servers': []}), flush=True)\n"
            "sync = Path(os.environ['BENCH_SYNC_DIR'])\n"
            "is_leader = 'shelf/expiry.py' in prompt\n"
            "me = sync / ('leader.started' if is_leader else 'dep.started')\n"
            "peer = sync / ('dep.started' if is_leader else 'leader.started')\n"
            "me.write_text('1', encoding='utf-8')\n"
            "deadline = time.monotonic() + 5.0\n"
            "while not peer.is_file() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
            "if not peer.is_file():\n"
            "    sys.stderr.write('peer did not overlap concurrently\\n')\n"
            "    sys.exit(9)\n"
            "if is_leader:\n"
            "    p = Path('shelf/dates.py')\n"
            "    t = p.read_text(encoding='utf-8')\n"
            "    t = t.replace('def days_left(day):', 'def days_left(day, *, on):')\n"
            "    t = t.replace('(day - datetime.date.today()).days', '(day - on).days')\n"
            "    p.write_text(t, encoding='utf-8')\n"
            "print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, "
            "'num_turns': 1, 'duration_ms': 10, 'total_cost_usd': 0.0, 'permission_denials': [], "
            "'usage': {'input_tokens': 1, 'output_tokens': 1, 'cache_creation_input_tokens': 0, "
            "'cache_read_input_tokens': 0}}), flush=True)\n" % (list(driver.SESSION_TOOLS),),
        )
        out = self.root / "broadcast-overlap"
        done = self.run_driver(
            "--arm", "broadcast", "--family", "private_decision", "--sessions", "2", "--seed", "1",
            "--agent", "claude", "--time-limit", "15", "--repair-time-limit", "15",
            "--run", "--output", str(out),
            env_extra={
                driver.CLAUDE_CONFIG_ENV: str(config_dir),
                driver.CLAUDE_BIN_ENV: str(overlap_cli),
                "BENCH_SYNC_DIR": str(sync_dir),
            },
        )
        # Both processes met at the concurrent rendezvous and exited 0 (would exit 9 if serialized).
        record = json.loads((out / "record.json").read_text(encoding="utf-8"))
        driver.validate(record, driver.load_schema())
        self.assertEqual(record["status"], "succeeded", done.stdout + done.stderr)
        self.assertEqual(record["attempts"][0]["process_statuses"], {"s1": "succeeded", "s2": "succeeded"})
        self.assertEqual(record["broadcast"]["status"], "sent")
        self.assertIn("def days_left(day, *, on):", record["broadcast"]["line"])

    def test_change_not_made_is_kept_as_failed_attempt_and_reconciled_with_summary(self):
        schema = driver.load_schema()
        for arm in ("broadcast", "worktrees"):
            with self.subTest(arm=arm):
                out = self.root / ("workaround-" + arm)
                done = self.run_driver(
                    "--arm", arm, "--family", "discovered_change", "--sessions", "2", "--seed", "1",
                    "--standin-mode", "workaround", "--run", "--output", str(out),
                )
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                record = json.loads((out / "record.json").read_text(encoding="utf-8"))
                driver.validate(record, schema)
                self.assertEqual(record["interface_change"], "change_not_made")
                self.assertEqual(record["integrated_tests"], "failed")
                self.assertEqual(record["tasks_accepted"], 0)
                self.assertEqual(record["repair"]["status"], "not_run")
                self.assertIn("change_not_made", record["repair"]["reason"])
                if arm == "broadcast":
                    self.assertEqual(record["broadcast"]["status"], "none")
                    self.assertIsNone(record["broadcast"]["line"])
                    self.assertEqual(record["broadcast"]["delivered_to"], [])

                # Adopted K1 #218/#221 rule skips repair on completed change_not_made,
                # while #966 keeps the attempt row with its explicit outcome and never drops it.
                rows = self.load_attempts(out)
                self.assertEqual(len(rows), 1)
                self.assertEqual(rows, record["attempts"])
                self.assertEqual(rows[0]["attempt"], 1)
                self.assertEqual(rows[0]["kind"], "initial")
                self.assertEqual(rows[0]["integrated_tests"], "failed")
                self.assertEqual(rows[0]["tasks_accepted"], 0)
                self.assertEqual(rows[0]["interface_change"], "change_not_made")
                self.assertEqual(rows[0]["outcome"], "change_not_made")
                self.assertEqual(rows[0]["excluded_as"], "change_not_made")
                self.assertIn("change_not_made", rows[0]["reason"])

                # Cost report keeps the failed trial with 0 accepted tasks.
                trial_row, _ = cost_report.extract_trial(out.name, record)
                self.assertEqual(trial_row["first_pass_verdict"], "failed")
                self.assertEqual(trial_row["final_accepted"], 0)

                # K1 summary explicitly counts change_not_made apart from compared trials.
                summary = driver.summarize([record])[0]
                self.assertEqual((summary["trials"], summary["change_not_made"], summary["compared"]), (1, 1, 0))

    def test_sequential_arm_dry_runs_hand_off_real_commits_and_pass(self):
        schema = driver.load_schema()
        for family, sessions in (("private_decision", 2), ("private_decision", 5),
                                 ("discovered_change", 2), ("rename_vs_new_caller", 2)):
            with self.subTest(family=family, sessions=sessions):
                out = self.root / ("sequential-%s-n%d" % (family, sessions))
                done = self.run_driver(
                    "--arm", "sequential", "--family", family, "--sessions", str(sessions),
                    "--seed", "1", "--run", "--output", str(out),
                )
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                record = json.loads((out / "record.json").read_text(encoding="utf-8"))
                driver.validate(record, schema)
                self.assertEqual(record["status"], "succeeded")
                self.assertEqual(record["integrated_tests"], "passed")
                self.assertEqual(record["tasks_accepted"], sessions)
                self.assertEqual(record["duplicate_work"], 0)
                self.assertEqual(record["repair"]["status"], "not_needed")
                self.assertTrue(record["cost"]["correct_result"])

                order = record["handoff_order"]
                self.assertEqual(len(order), sessions)
                # Confirm the last checkout's real Git history contains the leader's commit.
                last_clone = out / "work" / ("s%d" % order[-1])
                leader_clone = out / "work" / ("s%d" % order[0])
                leader_head = git("rev-parse", "HEAD", cwd=leader_clone).stdout.strip()
                anc = git("merge-base", "--is-ancestor", leader_head, "HEAD", cwd=last_clone)
                self.assertEqual(anc.returncode, 0)

                if family in tasks.INTERFACE_FAMILIES:
                    self.assertEqual(record["stale_callers"]["status"], "reported")
                    self.assertEqual(record["stale_callers"]["writes_admitted"], 0)
                    self.assertEqual(record["stale_callers"]["unfixed"], 0)

                rows = self.load_attempts(out)
                self.assertEqual(len(rows), 1)
                self.assertEqual(rows, record["attempts"])

    def test_single_agent_arm_dry_runs_pass_with_one_session_and_no_double_counting(self):
        schema = driver.load_schema()
        for family in ("private_decision", "discovered_change", "rename_vs_new_caller", "contradictory_defaults"):
            with self.subTest(family=family):
                out = self.root / ("single-%s" % family)
                done = self.run_driver(
                    "--arm", "single_agent", "--family", family, "--sessions", "2",
                    "--seed", "1", "--run", "--output", str(out),
                )
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                record = json.loads((out / "record.json").read_text(encoding="utf-8"))
                driver.validate(record, schema)
                self.assertEqual(record["status"], "succeeded")
                self.assertEqual(record["integrated_tests"], "passed")
                self.assertEqual(record["tasks_total"], 2)
                self.assertEqual(record["tasks_accepted"], 2)
                self.assertEqual(record["turns"], 1)
                self.assertEqual(record["tool_check"]["status"], "passed")
                self.assertEqual(record["repair"]["status"], "not_needed")
                self.assertTrue(record["cost"]["correct_result"])
                self.assertTrue((out / "work" / "s1").is_dir())
                self.assertFalse((out / "work" / "s2").exists())

                rows = self.load_attempts(out)
                self.assertEqual(len(rows), 1)
                self.assertEqual(rows[0]["process_statuses"], {"s1": "succeeded"})
                self.assertEqual(rows[0]["turns"], 1)

    def _assert_repair_regression(self, arm, extra_args=()):
        schema = driver.load_schema()
        out = self.root / ("repair-" + arm)
        done = self.run_driver(
            "--arm", arm, "--family", "private_decision", "--sessions", "2", "--seed", "1",
            "--standin-mode", "ignore", *extra_args, "--run", "--output", str(out),
        )
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        record = json.loads((out / "record.json").read_text(encoding="utf-8"))
        driver.validate(record, schema)
        self.assertEqual(record["integrated_tests"], "failed")
        self.assertEqual(record["tasks_accepted"], 1)
        self.assertGreaterEqual(record["semantic_conflicts"], 1)
        self.assertEqual(record["repair"]["status"], "ran")
        self.assertTrue(record["repair"]["succeeded"])
        self.assertEqual(record["repair"]["integrated_tests"], "passed")
        self.assertEqual(record["repair"]["tasks_accepted"], 2)
        self.assertTrue(record["cost"]["correct_result"])

        rows = self.load_attempts(out)
        self.assertEqual(len(rows), 2)
        self.assertEqual(rows, record["attempts"])
        self.assertEqual(
            (rows[0]["attempt"], rows[0]["kind"], rows[0]["status"], rows[0]["outcome"],
             rows[0]["integrated_tests"], rows[0]["tasks_accepted"]),
            (1, "initial", "succeeded", "failed", "failed", 1),
        )
        self.assertEqual(
            (rows[1]["attempt"], rows[1]["kind"], rows[1]["status"], rows[1]["outcome"],
             rows[1]["integrated_tests"], rows[1]["tasks_accepted"]),
            (2, "repair", "succeeded", "passed", "passed", 2),
        )

    def test_every_arm_runs_one_repair_attempt_after_combined_tests_fail_and_records_two_rows(self):
        for arm in ("worktrees", "broadcast", "sequential", "single_agent"):
            with self.subTest(arm=arm):
                self._assert_repair_regression(arm)

    def test_langspan_arm_runs_one_repair_attempt_after_combined_tests_fail_and_records_two_rows(self):
        langspan = os.environ.get("LANGSPAN_BENCH_LANGSPAN")
        if not langspan:
            self.skipTest("set LANGSPAN_BENCH_LANGSPAN to run the langspan arm repair regression")
        self._assert_repair_regression("langspan", ("--langspan", langspan))

    def test_refused_failed_and_timed_out_attempts_are_all_kept_as_rows(self):
        schema = driver.load_schema()
        config_dir = self.root / "claude-config"
        config_dir.mkdir()

        # 1. Refused preflight writes 1 attempt row.
        refused_out = self.root / "refused-broadcast"
        env_no_cfg = {k: v for k, v in os.environ.items() if k != driver.CLAUDE_CONFIG_ENV}
        refused = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "driver.py"), "--arm", "broadcast",
             "--family", "private_decision", "--sessions", "2", "--seed", "1",
             "--agent", "claude", "--run", "--output", str(refused_out)],
            capture_output=True, text=True, timeout=30, env=env_no_cfg,
        )
        self.assertEqual(refused.returncode, 2)
        refused_rec = json.loads((refused_out / "record.json").read_text(encoding="utf-8"))
        driver.validate(refused_rec, schema)
        refused_rows = self.load_attempts(refused_out)
        self.assertEqual(len(refused_rows), 1)
        self.assertEqual((refused_rows[0]["attempt"], refused_rows[0]["status"], refused_rows[0]["outcome"],
                          refused_rows[0]["excluded_as"]), (1, "refused", "refused", "refused"))
        self.assertEqual(refused_rec["broadcast"]["status"], "not_run")

        # 2. Non-zero exit failure in single_agent keeps both initial failure and repair failure rows
        #    (a crashed run is never misclassified as excluded change_not_made).
        fail_cli = write_fake_claude(
            self.root / "fail-claude",
            "import json, sys\n"
            "print(json.dumps({'type': 'system', 'subtype': 'init', 'session_id': 'f1', "
            "'tools': %r, 'mcp_servers': []}), flush=True)\n"
            "sys.exit(7)" % (list(driver.SESSION_TOOLS),),
        )
        fail_out = self.root / "failed-single"
        failed = self.run_driver(
            "--arm", "single_agent", "--family", "private_decision", "--sessions", "2", "--seed", "1",
            "--agent", "claude", "--run", "--output", str(fail_out),
            env_extra={driver.CLAUDE_CONFIG_ENV: str(config_dir), driver.CLAUDE_BIN_ENV: str(fail_cli)},
        )
        self.assertEqual(failed.returncode, 1, failed.stdout + failed.stderr)
        fail_rec = json.loads((fail_out / "record.json").read_text(encoding="utf-8"))
        driver.validate(fail_rec, schema)
        self.assertIsNone(driver.excluded_as(fail_rec))
        fail_rows = self.load_attempts(fail_out)
        self.assertEqual(len(fail_rows), 2)
        self.assertEqual((fail_rows[0]["attempt"], fail_rows[0]["kind"], fail_rows[0]["status"],
                          fail_rows[0]["outcome"], fail_rows[0]["excluded_as"]),
                         (1, "initial", "failed", "failed", None))
        self.assertEqual(fail_rows[0]["process_statuses"], {"s1": "failed"})
        self.assertEqual((fail_rows[1]["attempt"], fail_rows[1]["kind"], fail_rows[1]["status"],
                          fail_rows[1]["outcome"]),
                         (2, "repair", "failed", "failed"))
        self.assertEqual(fail_rows[1]["process_statuses"], {"repair": "failed"})

        # 3. Real timeout on dependent in broadcast AND real timeout on repair attempt.
        #    Leader makes the real days_left(day, *, on) change; dependent times out;
        #    repair round starts and times out past --repair-time-limit 1.
        timeout_cli = write_fake_claude(
            self.root / "timeout-claude",
            "import json, sys, time\n"
            "from pathlib import Path\n"
            "prompt = sys.argv[sys.argv.index('-p') + 1]\n"
            "print(json.dumps({'type': 'system', 'subtype': 'init', 'session_id': 't1', "
            "'tools': %r, 'mcp_servers': []}), flush=True)\n"
            "if 'shelf/expiry.py' in prompt and 'The combined result fails.' not in prompt:\n"
            "    p = Path('shelf/dates.py')\n"
            "    t = p.read_text(encoding='utf-8')\n"
            "    t = t.replace('def days_left(day):', 'def days_left(day, *, on):')\n"
            "    t = t.replace('(day - datetime.date.today()).days', '(day - on).days')\n"
            "    p.write_text(t, encoding='utf-8')\n"
            "    print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, "
            "'num_turns': 1, 'duration_ms': 10, 'total_cost_usd': 0.0, 'permission_denials': [], "
            "'usage': {'input_tokens': 1, 'output_tokens': 1, 'cache_creation_input_tokens': 0, "
            "'cache_read_input_tokens': 0}}), flush=True)\n"
            "    sys.exit(0)\n"
            "time.sleep(30)\n" % (list(driver.SESSION_TOOLS),),
        )
        timeout_out = self.root / "timeout-broadcast"
        timed = self.run_driver(
            "--arm", "broadcast", "--family", "private_decision", "--sessions", "2", "--seed", "1",
            "--agent", "claude", "--time-limit", "1.5", "--repair-time-limit", "1.5",
            "--run", "--output", str(timeout_out),
            env_extra={driver.CLAUDE_CONFIG_ENV: str(config_dir), driver.CLAUDE_BIN_ENV: str(timeout_cli)},
        )
        self.assertEqual(timed.returncode, 1, timed.stdout + timed.stderr)
        t_rec = json.loads((timeout_out / "record.json").read_text(encoding="utf-8"))
        driver.validate(t_rec, schema)
        self.assertEqual(t_rec["status"], "timed_out")
        self.assertEqual(t_rec["broadcast"]["status"], "sent")
        self.assertIn("def days_left(day, *, on):", t_rec["broadcast"]["line"])
        self.assertEqual(t_rec["repair"]["status"], "ran")
        self.assertEqual(t_rec["repair"]["process_status"], "timed_out")

        t_rows = self.load_attempts(timeout_out)
        self.assertEqual(len(t_rows), 2)
        self.assertEqual(t_rows, t_rec["attempts"])
        self.assertEqual((t_rows[0]["attempt"], t_rows[0]["kind"], t_rows[0]["status"], t_rows[0]["outcome"]),
                         (1, "initial", "timed_out", "timed_out"))
        self.assertEqual((t_rows[1]["attempt"], t_rows[1]["kind"], t_rows[1]["status"], t_rows[1]["outcome"]),
                         (2, "repair", "timed_out", "timed_out"))
        self.assertEqual(t_rows[1]["process_statuses"], {"repair": "timed_out"})

    def test_matrix_runs_and_reports_all_interface_comparison_arms(self):
        out = self.root / "matrix-out"
        done = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "matrix.py"), "run",
             "--families", "private_decision", "--sessions", "2", "--seeds", "1",
             "--arms", "worktrees", "broadcast", "sequential", "single_agent",
             "--output", str(out)],
            capture_output=True, text=True, timeout=180,
        )
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        report_path = self.root / "results.md"
        rep = subprocess.run(
            [sys.executable, "-I", "-B", str(HERE / "matrix.py"), "report",
             str(out), "--output", str(report_path)],
            capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(rep.returncode, 0, rep.stdout + rep.stderr)
        text = report_path.read_text(encoding="utf-8")
        rows = {
            arm: next(line for line in text.splitlines() if line.startswith("| private_decision-n2-s1-" + arm))
            for arm in ("worktrees", "broadcast", "sequential", "single_agent")
        }
        self.assertIn("| failed |", rows["worktrees"])
        self.assertIn("| ran: passed |", rows["worktrees"])
        for arm in ("broadcast", "sequential", "single_agent"):
            self.assertIn("| passed |", rows[arm])
            self.assertIn("| not_needed |", rows[arm])


if __name__ == "__main__":
    unittest.main()
