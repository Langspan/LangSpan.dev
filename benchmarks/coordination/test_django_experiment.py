"""Unmetered ($0 API spend) test suite for benchmarks/coordination/django_experiment.py (#967).

Covers:
- Cyclic ``(k + a) mod 5`` schedule across all 36 frozen STALE Django tasks (180 trials).
- Full 5-arm standin execution with real temporary Git repos and real ``django_grader.py``
  Checks 1-3 (attempt 1 pass, stale -> repair pass, stale -> repair fail, change_not_made -> repair).
- Resumability from existing ``attempts.jsonl`` with zero duplicate rows.
- Every hard stopping rule (per-condition USD, per-condition tokens including null USD,
  full-experiment USD and tokens, 2 consecutive setup/tool_check failures, 3 consecutive
  refused / auth-quota / zero-turn crashes).
- Claude Code frozen controls, env isolation, stream-json parsing, and local fake-CLI guard test.
- Statistical ``summarize`` output (Wilson 95% CI, exact McNemar p + Holm-Bonferroni,
  Wilcoxon signed-rank + seeded bootstrap 95% CI, cost per accepted task, pre-registered
  decision rule on partial vs complete 36-task matrices).
- Optional env-gated real-Django standin smoke test.
"""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import django_evidence as evidence  # noqa: E402
import django_experiment as exp  # noqa: E402
import driver  # noqa: E402
import test_django_fixture  # noqa: E402


class PublicEvidenceTests(unittest.TestCase):
    def test_recovered_trial_links_to_its_own_complete_attempt_file(self):
        identity = {"run_id": "0123", "task_id": "task", "arm": "broadcast"}
        attempt = {"attempt": 1}
        record = {**identity, "attempts": [attempt]}
        with tempfile.TemporaryDirectory() as tmp:
            trials = Path(tmp)
            recovered = trials / "task-broadcast-0123"
            recovered.mkdir()
            (recovered / "record.json").write_text(json.dumps(record))
            attempts = recovered / "attempts.jsonl"
            attempts.write_text(json.dumps({**identity, **attempt}) + "\n")
            self.assertEqual(evidence.reconcile_attempt_files(trials, [record]), {"0123": recovered})
            attempts.write_text("")
            with self.assertRaisesRegex(ValueError, "per-attempt file"):
                evidence.reconcile_attempt_files(trials, [record])

    def test_provider_evidence_reads_only_numeric_errors_from_native_result_events(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "transcript-s1.jsonl"
            self.assertIsNone(evidence.provider_errors(path))
            events = [
                {"type": "assistant", "api_error_status": 500, "is_error": True},
                {"type": "result", "api_error_status": 403, "is_error": False},
                {"type": "result", "api_error_status": "private provider text", "is_error": True},
                {"type": "result", "api_error_status": 429, "is_error": True, "result": "private"},
            ]
            path.write_text("".join(json.dumps(event) + "\n" for event in events))
            self.assertEqual(evidence.provider_errors(path), [429])

    def test_failed_attempt_keeps_unknown_cost_without_exporting_free_text(self):
        private = "private native prompt and private filesystem path"
        row = {
            "task_id": exp.FROZEN_TASK_IDS[0], "arm": "broadcast",
            "status": "auth_quota_error", "tokens": None, "cost_usd": None,
            "broadcast": {"status": "none", "bytes": 0, "line": private},
            "error": private, "attempts": [{
                "attempt": 1, "kind": "initial", "outcome": "auth_quota_error",
                "wall_clock_s": 2, "reason": private, "cost_usd": None,
                "tool_check": {"status": "passed", "unexpected": [private]},
            }],
        }
        trial, attempts = evidence.public_trial(row)
        self.assertNotIn(private, json.dumps([trial, attempts]))
        self.assertIsNone(trial["cost_usd"])
        self.assertIsNone(attempts[0]["cost_usd"])
        self.assertEqual(attempts[0]["reason"], "auth_quota_error")
        self.assertEqual(attempts[0]["tool_check"], {"status": "passed"})
        row["status"] = private
        with self.assertRaisesRegex(ValueError, "unreviewed public value in status"):
            evidence.public_trial(row)


def _make_synthetic_catalog(root, base_commit, task_ids=None):
    """Create a synthetic tasks JSONL covering phone2numeric mechanisms against BASE_COMMIT."""
    if task_ids is None:
        task_ids = [
            "phone2numeric__rename",
            "phone2numeric__signature",
            "phone2numeric__rettype",
        ]
    catalog = root / "tasks.jsonl"
    lines = []
    for tid in task_ids:
        helper, _, mech = tid.partition("__")
        lines.append(json.dumps({
            "id": tid,
            "symbol": f"django.utils.text.{helper}",
            "mechanism": mech,
            "anchored_to_pair": "django__18361_20309",
            "base_commit": base_commit,
            "target": "utils_tests.test_text",
            "task_B": "Implement phone2numeric_clean(phone) removing spaces and hyphens using phone2numeric.",
            "oracle_test": "self.assertEqual(m.phone2numeric_clean('800-COLLECT'), '8002655328')",
        }))
    catalog.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return catalog


def _run_cli(*args, env_extra=None):
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    return subprocess.run(
        [sys.executable, "-I", "-B", str(HERE / "django_experiment.py"), *args],
        capture_output=True, text=True, timeout=180, env=env,
    )


def _synthetic_summary_row(task_idx, task_id, mech, arm, first_pass, post_pass,
                           total_tokens=1000, cost_usd=0.05, wall_s=10.0,
                           repair_ran=None, silent_int=False, status="succeeded"):
    if repair_ran is None:
        repair_ran = not first_pass
    tasks_acc = 2 if post_pass else 0
    return {
        "schema_version": 1,
        "run_id": f"r-{task_idx}-{arm}",
        "prereg_commit": "a" * 40,
        "runner_commit": "b" * 40,
        "stale_commit": exp.STALE_PIN,
        "base_commit": "c" * 40,
        "task_index": task_idx,
        "task_id": task_id,
        "helper": task_id.split("__")[0],
        "symbol": f"django.utils.text.{task_id.split('__')[0]}",
        "mechanism": mech,
        "target": "utils_tests.test_text",
        "arm": arm,
        "arm_order": 1,
        "agent": "claude-code",
        "model": "claude-opus-5-5",
        "dry_run": False,
        "agent_cli_version": "2.1.332 (Claude Code)",
        "python_version": "3.12.11",
        "status": status,
        "first_pass_passed": first_pass,
        "repair_needed": repair_ran,
        "repair_status": "ran" if repair_ran else "not_needed",
        "repair_outcome": ("passed" if post_pass else "failed") if repair_ran else None,
        "correct_result": post_pass,
        "tasks_total": 2,
        "tasks_accepted": tasks_acc,
        "interface_change": "made",
        "silent_interference": silent_int,
        "textual_conflict": False,
        "tokens": (
            None if total_tokens is None else {
                "input": total_tokens // 4,
                "cache_read": total_tokens // 2,
                "cache_creation": total_tokens // 8,
                "output": total_tokens - (total_tokens // 4) - (total_tokens // 2) - (total_tokens // 8),
            }
        ),
        "total_tokens": total_tokens,
        "cost_usd": cost_usd,
        "wall_clock_s": wall_s,
    }


class ScheduleTests(unittest.TestCase):
    def test_prereg_task_list_matches_36_frozen_ids(self):
        parsed = exp.parse_prereg_task_ids()
        self.assertEqual(len(parsed), 36)
        self.assertEqual(parsed, exp.FROZEN_TASK_IDS)

    def test_cyclic_schedule_all_36_tasks_180_trials_exact_order_no_duplicates(self):
        tasks = [
            {"task_index": k, "task_id": tid}
            for k, tid in enumerate(exp.FROZEN_TASK_IDS, 1)
        ]
        sched = exp.build_schedule(tasks)
        self.assertEqual(len(sched), 180)
        # No duplicate (task_id, arm) pairs.
        pairs = [(item["task_id"], item["arm"]) for item in sched]
        self.assertEqual(len(set(pairs)), 180)

        # Verify exact (k + a) mod 5 rotation for every task k = 1..36.
        for k in range(1, 37):
            slice_k = sched[(k - 1) * 5 : k * 5]
            expected_arms = [exp.ARMS[(k + a) % 5] for a in range(5)]
            self.assertEqual([s["arm"] for s in slice_k], expected_arms)
            self.assertEqual([s["arm_order"] for s in slice_k], [1, 2, 3, 4, 5])
            self.assertTrue(all(s["task_index"] == k for s in slice_k))

        # Verify balanced slot distribution across all 36 tasks (7 or 8 per arm in each slot).
        for slot in range(5):
            counts = {arm: 0 for arm in exp.ARMS}
            for k in range(36):
                counts[sched[k * 5 + slot]["arm"]] += 1
            for arm, c in counts.items():
                self.assertIn(c, (7, 8), (slot, arm, c))


class StandinExecutionAndRepairTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="django-exp-test-")
        self.root = Path(self.temp.name).resolve()
        self.django_repo, self.base = test_django_fixture.make_synthetic_django_repo(self.root)
        self.catalog = _make_synthetic_catalog(self.root, self.base)

    def tearDown(self):
        self.temp.cleanup()

    def test_full_five_arm_pass_all_three_mechanisms(self):
        out = self.root / "run-pass"
        done = _run_cli(
            "run",
            "--django", str(self.django_repo),
            "--tasks-json", str(self.catalog),
            "--out-dir", str(out),
            "--agent", "standin",
            "--standin-mode", "pass",
        )
        self.assertEqual(done.returncode, exp.EXIT_OK, done.stdout + done.stderr)
        summary = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(summary["status"], "completed")
        self.assertEqual(summary["executed_this_run"], 15)  # 3 mechanisms * 5 arms
        self.assertEqual(summary["skipped_resumed"], 0)

        attempts_path = out / "attempts.jsonl"
        self.assertEqual(attempts_path.stat().st_mode & 0o777, 0o600)
        rows = exp.load_attempts_jsonl(attempts_path)
        self.assertEqual(len(rows), 15)
        for row in rows:
            self.assertTrue(row["first_pass_passed"], row)
            self.assertTrue(row["correct_result"], row)
            self.assertEqual(row["tasks_accepted"], 2)
            self.assertFalse(row["repair_needed"])
            self.assertEqual(row["repair_status"], "not_needed")
            self.assertIsNone(row["attempt_2"])
            self.assertEqual(len(row["attempts"]), 1)
            self.assertEqual(len(row["prereg_commit"]), 40)
            self.assertEqual(row["agent_cli_version"], "standin")
            if row["arm"] == "broadcast":
                self.assertEqual(row["broadcast"]["status"], "sent")
                self.assertLessEqual(row["broadcast"]["bytes"], 240)
                self.assertEqual(row["broadcast"]["delivered_to"], [2])

    def test_stale_then_repair_pass_and_fail_and_change_not_made(self):
        # 1. stale_then_repair_pass
        out_rp = self.root / "run-repair-pass"
        done_rp = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out_rp), "--agent", "standin",
            "--standin-mode", "stale_then_repair_pass", "--limit-tasks", "1",
        )
        self.assertEqual(done_rp.returncode, exp.EXIT_OK, done_rp.stdout + done_rp.stderr)
        rows_rp = exp.load_attempts_jsonl(out_rp / "attempts.jsonl")
        self.assertEqual(len(rows_rp), 5)
        for row in rows_rp:
            self.assertFalse(row["first_pass_passed"])
            self.assertTrue(row["repair_needed"])
            self.assertEqual(row["repair_status"], "ran")
            self.assertEqual(row["repair_outcome"], "passed")
            self.assertTrue(row["correct_result"])
            self.assertEqual(row["tasks_accepted"], 2)
            self.assertEqual(len(row["attempts"]), 2)
            trial = next((out_rp / "trials").glob(f"*-{row['arm']}"))
            attempts = exp.load_attempts_jsonl(trial / "attempts.jsonl")
            self.assertEqual([a["kind"] for a in attempts], ["initial", "repair"])
            self.assertTrue(all(a["elapsed_s"] >= 0 for a in attempts))
            if row["arm"] in ("worktrees", "broadcast", "langspan"):
                self.assertTrue(row["silent_interference"], row["arm"])

        # 2. stale_then_repair_fail
        out_rf = self.root / "run-repair-fail"
        done_rf = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out_rf), "--agent", "standin",
            "--standin-mode", "stale_then_repair_fail", "--limit-tasks", "1",
        )
        self.assertEqual(done_rf.returncode, exp.EXIT_OK, done_rf.stdout + done_rf.stderr)
        rows_rf = exp.load_attempts_jsonl(out_rf / "attempts.jsonl")
        self.assertEqual(len(rows_rf), 5)
        for row in rows_rf:
            self.assertFalse(row["first_pass_passed"])
            self.assertEqual(row["repair_status"], "ran")
            self.assertEqual(row["repair_outcome"], "failed")
            self.assertFalse(row["correct_result"])
            self.assertEqual(row["tasks_accepted"], 0)
            self.assertEqual(len(row["attempts"]), 2)

        # 3. change_not_made triggers repair attempt 2 and passes
        out_cnm = self.root / "run-cnm"
        done_cnm = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out_cnm), "--agent", "standin",
            "--standin-mode", "change_not_made_then_repair_pass", "--limit-tasks", "1",
        )
        self.assertEqual(done_cnm.returncode, exp.EXIT_OK, done_cnm.stdout + done_cnm.stderr)
        rows_cnm = exp.load_attempts_jsonl(out_cnm / "attempts.jsonl")
        self.assertEqual(len(rows_cnm), 5)
        for row in rows_cnm:
            self.assertEqual(row["interface_change"], "change_not_made")
            self.assertEqual(row["attempt_1"]["outcome"], "change_not_made")
            self.assertEqual(row["attempt_1"]["excluded_as"], "change_not_made")
            self.assertTrue(row["repair_needed"])
            self.assertEqual(row["repair_status"], "ran")
            self.assertEqual(row["repair_outcome"], "passed")
            self.assertEqual(row["final_interface_change"], "made")
            self.assertTrue(row["correct_result"])
            self.assertEqual(row["tasks_accepted"], 2)

    def test_per_trial_budget_cap_blocks_attempt_2(self):
        out = self.root / "run-trial-cap"
        done = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--standin-mode", "stale_then_repair_pass", "--limit-tasks", "1",
            "--arms", "worktrees",
            "--per-trial-token-cap", "1000",
        )
        self.assertEqual(done.returncode, exp.EXIT_OK, done.stdout + done.stderr)
        rows = exp.load_attempts_jsonl(out / "attempts.jsonl")
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["repair_status"], "not_run")
        self.assertIn("per-trial budget ceiling", rows[0]["repair_reason"])
        self.assertIsNone(rows[0]["attempt_2"])
        self.assertFalse(rows[0]["correct_result"])

    def test_resume_rejects_mismatched_records_without_changing_evidence(self):
        out = self.root / "mixed"
        args = ("run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
                "--out-dir", str(out), "--agent", "standin", "--limit-tasks", "1",
                "--arms", "single_agent")
        first = _run_cli(*args)
        self.assertEqual(first.returncode, exp.EXIT_OK, first.stderr)
        path = out / "attempts.jsonl"
        row = json.loads(path.read_text())
        row.update(agent="claude-code", dry_run=False)
        path.write_text(json.dumps(row) + "\n")
        originals = {p: p.read_bytes() for p in (path, out / "manifest.json")}
        resumed = _run_cli(*args)
        self.assertEqual(resumed.returncode, exp.EXIT_PREFLIGHT, resumed.stdout)
        self.assertIn("agent", resumed.stderr)
        self.assertEqual(originals, {p: p.read_bytes() for p in originals})

    def test_resumability_skips_completed_pairs_with_zero_duplicates(self):
        out = self.root / "run-resume"
        # First pass: run task 1 only (5 trials).
        d1 = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--standin-mode", "pass", "--limit-tasks", "1",
        )
        self.assertEqual(d1.returncode, exp.EXIT_OK, d1.stdout + d1.stderr)
        s1 = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(s1["executed_this_run"], 5)

        # Simulate mid-task interruption by truncating attempts.jsonl to 3 rows.
        all_5 = exp.load_attempts_jsonl(out / "attempts.jsonl")
        (out / "attempts.jsonl").write_text(
            "\n".join(json.dumps(r) for r in all_5[:3]) + "\n", encoding="utf-8"
        )

        # Second pass: run tasks 1 and 2 (10 total pairs); must skip 3 and run 7.
        d2 = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--standin-mode", "pass", "--limit-tasks", "2",
        )
        self.assertEqual(d2.returncode, exp.EXIT_OK, d2.stdout + d2.stderr)
        s2 = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(s2["skipped_resumed"], 3)
        self.assertEqual(s2["executed_this_run"], 7)
        self.assertEqual(s2["total_completed_pairs"], 10)

        rows = exp.load_attempts_jsonl(out / "attempts.jsonl")
        self.assertEqual(len(rows), 10)
        pairs = [(r["task_id"], r["arm"]) for r in rows]
        self.assertEqual(len(set(pairs)), 10)


class StoppingRuleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="django-exp-stop-")
        self.root = Path(self.temp.name).resolve()
        self.django_repo, self.base = test_django_fixture.make_synthetic_django_repo(self.root)
        self.catalog = _make_synthetic_catalog(self.root, self.base)

    def tearDown(self):
        self.temp.cleanup()

    def test_per_condition_usd_cap_stops_further_trials_for_capped_arm(self):
        out = self.root / "stop-arm-usd"
        # Single arm, 3 tasks: each worktrees trial has 2 sessions * $100 = $200 >= $180 cap.
        done = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--standin-mode", "high_cost",
            "--standin-tokens", "1000", "--standin-cost-usd", "100.0",
            "--arms", "worktrees",
            "--per-condition-usd-cap", "180.0",
            "--total-usd-cap", "10000.0",
        )
        self.assertEqual(done.returncode, exp.EXIT_BUDGET_STOP, done.stdout + done.stderr)
        rs = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs["status"], "stopped_budget")
        self.assertEqual(rs["executed_this_run"], 1)
        self.assertEqual(rs["skipped_arm_budget"], 2)
        self.assertEqual(len(exp.load_attempts_jsonl(out / "attempts.jsonl")), 1)

    def test_per_condition_token_cap_governs_when_cost_usd_is_null(self):
        out = self.root / "stop-arm-tokens-null-usd"
        # 2 sessions * 25M = 50M tokens/trial, cost_usd=null -> trial 1 (50M < 75M), trial 2 (100M >= 75M),
        # trial 3 must be skipped by token cap even though USD cap is tiny ($0.01) because cost_usd is null.
        done = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--standin-mode", "high_cost",
            "--standin-tokens", "25000000", "--standin-cost-usd", "null",
            "--arms", "worktrees",
            "--per-condition-token-cap", "75000000",
            "--per-condition-usd-cap", "0.01",
            "--total-token-cap", "500000000",
            "--total-usd-cap", "0.01",
        )
        self.assertEqual(done.returncode, exp.EXIT_BUDGET_STOP, done.stdout + done.stderr)
        rs = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs["status"], "stopped_budget")
        self.assertEqual(rs["executed_this_run"], 2)
        self.assertEqual(rs["skipped_arm_budget"], 1)
        self.assertTrue(rs["spend"]["by_arm"]["worktrees"]["token_ceiling_governs"])
        self.assertIsNone(rs["spend"]["by_arm"]["worktrees"]["usd"])

    def test_full_experiment_usd_and_token_caps_halt_matrix(self):
        # Full-experiment USD cap across all 5 arms.
        out_usd = self.root / "stop-total-usd"
        done_usd = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out_usd), "--agent", "standin",
            "--standin-mode", "high_cost",
            "--standin-tokens", "1000", "--standin-cost-usd", "50.0",
            "--per-condition-usd-cap", "500.0",
            "--total-usd-cap", "150.0",
        )
        self.assertEqual(done_usd.returncode, exp.EXIT_BUDGET_STOP, done_usd.stdout + done_usd.stderr)
        rs_usd = json.loads((out_usd / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs_usd["status"], "stopped_budget")
        self.assertIn("full-experiment USD ceiling", rs_usd["stop_reason"])
        self.assertLessEqual(rs_usd["executed_this_run"], 3)

        # Full-experiment token cap across all 5 arms.
        out_tok = self.root / "stop-total-tokens"
        done_tok = _run_cli(
            "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
            "--out-dir", str(out_tok), "--agent", "standin",
            "--standin-mode", "high_cost",
            "--standin-tokens", "20000000", "--standin-cost-usd", "null",
            "--per-condition-token-cap", "200000000",
            "--total-token-cap", "60000000",
        )
        self.assertEqual(done_tok.returncode, exp.EXIT_BUDGET_STOP, done_tok.stdout + done_tok.stderr)
        rs_tok = json.loads((out_tok / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs_tok["status"], "stopped_budget")
        self.assertIn("full-experiment token ceiling", rs_tok["stop_reason"])
        self.assertLessEqual(rs_tok["executed_this_run"], 2)

    def test_two_consecutive_infra_failures_stop_immediately(self):
        for mode in ("setup_failed", "tool_check_failed"):
            with self.subTest(mode=mode):
                out = self.root / f"stop-infra-{mode}"
                done = _run_cli(
                    "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
                    "--out-dir", str(out), "--agent", "standin", "--standin-mode", mode,
                )
                self.assertEqual(done.returncode, exp.EXIT_INFRA_STOP, done.stdout + done.stderr)
                rs = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
                self.assertEqual(rs["status"], "stopped_infra_failure")
                self.assertEqual(rs["executed_this_run"], 2)
                self.assertEqual(rs["infra_streak"], 2)
                self.assertIn("2 consecutive", rs["stop_reason"])

    def test_three_consecutive_refused_auth_or_zero_turn_crash_stop_immediately(self):
        for mode in ("refused", "auth_quota_error", "zero_turn_crash"):
            with self.subTest(mode=mode):
                out = self.root / f"stop-auth-{mode}"
                done = _run_cli(
                    "run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
                    "--out-dir", str(out), "--agent", "standin", "--standin-mode", mode,
                )
                self.assertEqual(done.returncode, exp.EXIT_AUTH_STOP, done.stdout + done.stderr)
                rs = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
                self.assertEqual(rs["status"], "stopped_auth_quota")
                self.assertEqual(rs["executed_this_run"], 3)
                self.assertEqual(rs["auth_streak"], 3)
                self.assertIn("3 consecutive", rs["stop_reason"])

    def test_restart_preserves_outage_stop_until_external_fault_is_resolved(self):
        out = self.root / "restart"
        args = ("run", "--django", str(self.django_repo), "--tasks-json", str(self.catalog),
                "--out-dir", str(out), "--agent", "standin", "--standin-mode", "setup_failed")
        first = _run_cli(*args)
        self.assertEqual(first.returncode, exp.EXIT_INFRA_STOP, first.stderr)
        ledger = out / "attempts.jsonl"
        before = ledger.read_bytes()
        self.assertEqual(_run_cli(*args).returncode, exp.EXIT_INFRA_STOP)
        self.assertEqual(ledger.read_bytes(), before)
        retry = _run_cli(*args, "--resume-after-outage")
        self.assertEqual(retry.returncode, exp.EXIT_INFRA_STOP, retry.stderr)
        self.assertTrue(ledger.read_bytes().startswith(before))
        self.assertEqual(len(exp.load_attempts_jsonl(ledger)), 4)

    def test_non_consecutive_failures_reset_streak(self):
        tracker = exp.StoppingTracker()
        tracker.record_spend({"arm": "worktrees", "status": "setup_failed", "total_tokens": 0, "cost_usd": 0.0})
        self.assertIsNone(tracker.check_global_stop())
        tracker.record_spend({"arm": "broadcast", "status": "succeeded", "total_tokens": 100, "cost_usd": 0.01})
        self.assertEqual(tracker.infra_streak, 0)
        tracker.record_spend({"arm": "langspan", "status": "tool_check_failed", "total_tokens": 0, "cost_usd": 0.0})
        self.assertEqual(tracker.infra_streak, 1)
        self.assertIsNone(tracker.check_global_stop())


class ClaudeControlsAndPreflightTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="django-exp-ctrl-")
        self.root = Path(self.temp.name).resolve()

    def tearDown(self):
        self.temp.cleanup()

    def test_native_launch_caps_share_trial_allowance_and_release_unused_spend(self):
        argv = exp.build_claude_argv("claude", "p", "worktrees", exp.DEFAULT_MODEL, [],
                                    max_budget_usd=5.0)
        self.assertEqual(float(argv[argv.index("--max-budget-usd") + 1]), 5)
        tracker = exp.StoppingTracker()
        tracker.record_spend({"arm": "broadcast", "total_tokens": 100, "cost_usd": 177})
        self.assertEqual(tracker.trial_usd_allowance("broadcast", 15), 3)
        self.assertEqual(tracker.trial_usd_allowance("langspan", 15), 15)
        self.assertEqual(exp.initial_session_budget(15, 2), 5)
        self.assertEqual(exp.initial_session_budget(15, 1), 10)
        initial = [{"max_budget_usd": 5, "cost_usd": None}, {"max_budget_usd": 5, "cost_usd": 2}]
        self.assertEqual(exp.repair_usd_allowance(15, initial), 8)
        self.assertEqual(exp.repair_usd_allowance(15, [{"max_budget_usd": 10, "cost_usd": 16}]), 0)
        tracker.record_spend({"arm": "broadcast", "total_tokens": 4, "cost_usd": None})
        self.assertEqual(tracker.trial_usd_allowance("broadcast", 15), 15)

    def test_native_workers_receive_their_allocations_and_record_host_exhaustion(self):
        config = dict(launch_usd=12, single_agent_time_limit_s=2400, time_limit_s=1200,
                      python_exe=sys.executable)
        checkouts = [self.root / "s1", self.root / "s2"]
        def fake_session(**kwargs):
            argv = kwargs["argv"]
            amount = float(argv[argv.index("--max-budget-usd") + 1])
            result = json.dumps({"type": "result", "subtype": "error_max_budget_usd",
                                 "total_cost_usd": amount, "num_turns": 1})
            return exp.parse_claude_stream(result, "", 1, 1)
        with patch.object(driver, "agent_home", return_value=self.root), \
             patch.object(exp, "_run_bounded_guarded_session", side_effect=fake_session):
            sessions = exp._execute_claude_attempt_1(
                arm="worktrees", checkouts=checkouts, prompts=["A", "B"], config=config,
                work=self.root, trial_dir=self.root, state_dir=None, plan=None)
        self.assertEqual([s["max_budget_usd"] for s in sessions], [4, 4])
        self.assertTrue(all(s["host_budget_exhausted"] for s in sessions))
        self.assertEqual(exp.repair_usd_allowance(12, sessions), 4)
        tracker = exp.StoppingTracker()
        tracker.record_spend({"arm": "broadcast", "agent": "claude-code", "cost_usd": 1,
                              "total_tokens": None})
        tracker.record_spend({"arm": "langspan", "agent": "claude-code", "cost_usd": None,
                              "total_tokens": 123})
        self.assertEqual(tracker.check_global_stop()[1], "stopped_unknown_usage")

    def test_agent_path_uses_the_virtual_environment_when_python_is_a_symlink(self):
        bindir = self.root / "venv" / "bin"
        bindir.mkdir(parents=True)
        python = bindir / "python"
        python.symlink_to(sys.executable)
        env = exp.build_session_env({}, "claude", "worktrees", python)
        self.assertEqual(env["PATH"].split(os.pathsep)[0], str(bindir))

    def test_claude_argv_and_env_enforce_all_frozen_controls(self):
        denied = [self.root / "work" / "s2", self.root / "work" / "repo"]
        argv = exp.build_claude_argv(
            executable="/usr/local/bin/claude",
            prompt="Task A",
            arm="langspan",
            model="claude-opus-5-5",
            denied_paths=denied,
            python_exe="/opt/venv/bin/python",
            skill="SKILL TEXT",
            max_turns=60,
            is_repair=False, max_budget_usd=5,
        )
        self.assertIn("--strict-mcp-config", argv)
        self.assertIn("--disable-slash-commands", argv)
        self.assertIn("--append-system-prompt", argv)
        self.assertIn("--max-turns", argv)
        self.assertEqual(argv[argv.index("--max-turns") + 1], "60")
        self.assertEqual(argv[argv.index("--model") + 1], "claude-opus-5-5")
        self.assertEqual(argv[argv.index("--tools") + 1], ",".join(driver.SESSION_TOOLS))
        self.assertEqual(argv[argv.index("--settings") + 1], driver.MEMORY_SETTINGS)
        for forbidden in driver.FORBIDDEN_CLAUDE_FLAGS:
            self.assertNotIn(forbidden, argv)
        for tool in driver.DENIED_TOOLS:
            self.assertIn(tool, argv)
        for rule in driver.PEER_GIT_RULES:
            self.assertIn(rule, argv)

        # Repair uses worktrees config (no LangSpan skill or LangSpan tools).
        r_argv = exp.build_claude_argv(
            executable="/usr/local/bin/claude",
            prompt="Repair",
            arm="langspan",
            model="claude-opus-5-5",
            denied_paths=denied,
            python_exe="/opt/venv/bin/python",
            skill=None,
            is_repair=True, max_budget_usd=5,
        )
        self.assertNotIn("--append-system-prompt", r_argv)
        for lt in driver.LANGSPAN_TOOLS:
            self.assertNotIn(lt, r_argv)

        env = exp.build_session_env(
            {"PATH": "/usr/bin"}, "claude", "langspan", "/opt/venv/bin/python",
            config_dir="/tmp/claude-cfg", langspan="/opt/ls/bin/langspan", state_dir="/tmp/lsb-1",
        )
        self.assertEqual(env["PYTHONPATH"], ".")
        self.assertEqual(env["PYTHONDONTWRITEBYTECODE"], "1")
        self.assertEqual(env[driver.MEMORY_ENV], "1")
        self.assertEqual(env["CLAUDE_CONFIG_DIR"], "/tmp/claude-cfg")
        self.assertEqual(env["LANGSPAN_STATE_DIR"], "/tmp/lsb-1")
        self.assertTrue(env["PATH"].startswith("/opt/ls/bin" + os.pathsep + "/opt/venv/bin"))

    def test_parse_claude_stream_extracts_all_four_tokens_cost_and_errors(self):
        stream = "\n".join([
            json.dumps({"type": "system", "subtype": "init", "tools": list(driver.SESSION_TOOLS)}),
            json.dumps({
                "type": "result", "subtype": "success", "is_error": False,
                "num_turns": 4, "duration_ms": 12345, "total_cost_usd": 1.25,
                "permission_denials": [], "modelUsage": {"claude-opus-5-5": {}},
                "usage": {
                    "input_tokens": 1000,
                    "output_tokens": 400,
                    "cache_creation_input_tokens": 2000,
                    "cache_read_input_tokens": 5000,
                },
            }),
            json.dumps({"type": driver.TOOL_CHECK_TYPE, "status": "passed", "unexpected": []}),
        ])
        parsed = exp.parse_claude_stream(stream, "", exit_code=0, wall_clock_s=12.5)
        self.assertEqual(parsed["status"], "succeeded")
        self.assertEqual(parsed["tokens"], {
            "input": 1000, "output": 400, "cache_creation": 2000, "cache_read": 5000,
        })
        self.assertEqual(parsed["total_tokens"], 8400)
        self.assertEqual(parsed["cost_usd"], 1.25)
        self.assertEqual(parsed["turns"], 4)
        self.assertFalse(parsed["auth_quota_error"])
        self.assertFalse(parsed["zero_turn_crash"])

        # HTTP 429 error detection.
        err_429 = exp.parse_claude_stream("", "HTTP 429 rate_limit_error", exit_code=1, wall_clock_s=1.0)
        self.assertEqual(err_429["status"], "auth_quota_error")
        self.assertTrue(err_429["auth_quota_error"])

        # Zero-turn host crash detection.
        crash = exp.parse_claude_stream(
            json.dumps({"type": driver.TOOL_CHECK_TYPE, "status": "passed", "unexpected": []}),
            "segmentation fault", exit_code=139, wall_clock_s=0.2,
        )
        self.assertEqual(crash["status"], "host_crash")
        self.assertTrue(crash["zero_turn_crash"])

    def test_preflight_refuses_mismatched_python_version_before_spending(self):
        django_repo, base = test_django_fixture.make_synthetic_django_repo(self.root)
        catalog = _make_synthetic_catalog(self.root, base)
        out = self.root / "bad-py"
        done = _run_cli(
            "run", "--django", str(django_repo), "--tasks-json", str(catalog),
            "--out-dir", str(out), "--agent", "standin",
            "--require-python-version", "9.9.99",
        )
        self.assertEqual(done.returncode, exp.EXIT_PREFLIGHT)
        rs = json.loads((out / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs["status"], "preflight_failed")
        self.assertIn("9.9.99", rs["stop_reason"])
        self.assertFalse((out / "attempts.jsonl").exists())

    def test_bounded_guarded_session_with_local_fake_cli(self):
        fake = self.root / "fake-claude"
        fake.write_text(
            f"#!{sys.executable} -I\n"
            "import json\n"
            f"print(json.dumps({{'type': 'system', 'subtype': 'init', 'tools': {list(driver.SESSION_TOOLS)!r}, 'mcp_servers': []}}), flush=True)\n"
            "print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, 'num_turns': 2, "
            "'duration_ms': 50, 'total_cost_usd': 0.12, 'permission_denials': [], "
            "'usage': {'input_tokens': 10, 'output_tokens': 20, 'cache_creation_input_tokens': 30, 'cache_read_input_tokens': 40}}), flush=True)\n",
            encoding="utf-8",
        )
        fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
        res = exp._run_bounded_guarded_session(
            argv=[str(fake)],
            env=dict(os.environ),
            cwd=self.root,
            transcript_path=self.root / "t.jsonl",
            stderr_path=self.root / "e.log",
            timeout_s=15,
            hooks=False,
        )
        self.assertEqual(res["status"], "succeeded")
        self.assertEqual(res["total_tokens"], 100)
        self.assertEqual(res["cost_usd"], 0.12)
        self.assertEqual(res["tool_check"]["status"], "passed")

        # Tool guard must reject an unexpected tool (WebSearch) and mark tool_check_failed.
        bad_fake = self.root / "bad-fake-claude"
        bad_fake.write_text(
            f"#!{sys.executable} -I\n"
            "import json\n"
            f"print(json.dumps({{'type': 'system', 'subtype': 'init', 'tools': {list(driver.SESSION_TOOLS) + ['WebSearch']!r}, 'mcp_servers': []}}), flush=True)\n",
            encoding="utf-8",
        )
        bad_fake.chmod(bad_fake.stat().st_mode | stat.S_IXUSR)
        bad_res = exp._run_bounded_guarded_session(
            argv=[str(bad_fake)],
            env=dict(os.environ),
            cwd=self.root,
            transcript_path=self.root / "t-bad.jsonl",
            stderr_path=self.root / "e-bad.log",
            timeout_s=15,
            hooks=False,
        )
        self.assertEqual(bad_res["status"], "tool_check_failed")
        self.assertEqual(bad_res["tool_check"]["status"], "failed")
        self.assertIn("WebSearch", bad_res["tool_check"]["unexpected"])

    def test_verify_bases_preflight_passes_and_blocks_on_failing_base(self):
        django_repo, base = test_django_fixture.make_synthetic_django_repo(self.root)
        catalog = _make_synthetic_catalog(self.root, base, ["phone2numeric__rename"])
        out_ok = self.root / "base-ok"
        ok = _run_cli(
            "run", "--django", str(django_repo), "--tasks-json", str(catalog),
            "--out-dir", str(out_ok), "--agent", "standin",
            "--verify-bases", "--plan-only",
        )
        self.assertEqual(ok.returncode, exp.EXIT_OK, ok.stdout + ok.stderr)
        base_rows = exp.load_attempts_jsonl(out_ok / "preflight-bases.jsonl")
        self.assertEqual(len(base_rows), 1)
        self.assertTrue(base_rows[0]["passed"])

        # Break the base test suite in a second repo and confirm preflight stops before any trial.
        broken_repo, _ = test_django_fixture.make_synthetic_django_repo(self.root / "broken-src")
        test_file = broken_repo / "tests/utils_tests/test_text.py"
        test_file.write_text(
            test_file.read_text(encoding="utf-8").replace("800-2655328", "WRONG"),
            encoding="utf-8",
        )
        driver.git("add", "-A", cwd=broken_repo)
        driver.git("commit", "-qm", "break base", cwd=broken_repo)
        broken_base = driver.git("rev-parse", "HEAD", cwd=broken_repo).stdout.strip()
        broken_cat = _make_synthetic_catalog(self.root / "broken-src", broken_base, ["phone2numeric__rename"])
        out_fail = self.root / "base-fail"
        bad = _run_cli(
            "run", "--django", str(broken_repo), "--tasks-json", str(broken_cat),
            "--out-dir", str(out_fail), "--agent", "standin",
            "--verify-bases",
        )
        self.assertEqual(bad.returncode, exp.EXIT_PREFLIGHT)
        rs = json.loads((out_fail / "run-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(rs["status"], "preflight_failed")
        self.assertIn("unmodified Django base check failed", rs["stop_reason"])
        self.assertFalse((out_fail / "attempts.jsonl").exists())


class StatisticalSummaryAndDecisionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="django-exp-sum-")
        self.root = Path(self.temp.name).resolve()

    def tearDown(self):
        self.temp.cleanup()

    def test_wilson_mcnemar_holm_and_wilcoxon_math(self):
        # Wilson 95% CI sanity checks.
        lo0, hi0 = exp.wilson_ci(0, 36)
        self.assertEqual(lo0, 0.0)
        self.assertGreater(hi0, 0.05)
        self.assertLess(hi0, 0.12)

        lo_half, hi_half = exp.wilson_ci(18, 36)
        self.assertAlmostEqual(lo_half + hi_half, 1.0, places=5)
        self.assertAlmostEqual(lo_half, 0.34465, places=3)

        lo_all, hi_all = exp.wilson_ci(36, 36)
        self.assertEqual(hi_all, 1.0)
        self.assertGreater(lo_all, 0.88)

        # Exact two-sided McNemar p-values.
        self.assertEqual(exp.mcnemar_exact_p(0, 0), 1.0)
        self.assertAlmostEqual(exp.mcnemar_exact_p(6, 0), 2 * (1 / 64), places=6)  # 0.03125
        self.assertAlmostEqual(exp.mcnemar_exact_p(10, 1), 2 * (1 + 11) / 2048, places=6)  # 0.01171875
        self.assertAlmostEqual(exp.mcnemar_exact_p(3, 1), 0.625, places=6)

        # Holm-Bonferroni adjustment.
        adj = exp.holm_bonferroni([0.01, 0.04, 0.03, 0.20])
        self.assertEqual(adj, [0.04, 0.09, 0.09, 0.2])

        # Wilcoxon signed-rank exact on clear positive shift.
        w = exp.wilcoxon_signed_rank([10, 20, 30, 40, 50, 60, 70, 80])
        self.assertEqual(w["statistic"], 0.0)
        self.assertAlmostEqual(w["p_value"], 2 / 256, places=6)

        # Bootstrap CI determinism with fixed seed.
        c1 = exp.bootstrap_median_ci([1, 2, 3, 4, 5, 6, 7, 8], resamples=500)
        c2 = exp.bootstrap_median_ci([1, 2, 3, 4, 5, 6, 7, 8], resamples=500)
        self.assertEqual(c1, c2)
        self.assertEqual(c1[0], 4.5)

    def test_decision_rule_incomplete_and_complete_outcomes(self):
        # 1. Incomplete matrix (< 36 tasks per arm) must explicitly mark incomplete.
        partial_rows = []
        for idx, tid in enumerate(exp.FROZEN_TASK_IDS[:10], 1):
            mech = tid.split("__")[1]
            for arm in exp.ARMS:
                toks = 1000 if arm == "broadcast" else 2000
                partial_rows.append(_synthetic_summary_row(idx, tid, mech, arm, True, True, total_tokens=toks))
        partial_sum = exp.summarize_attempts(partial_rows, bootstrap_resamples=200)
        self.assertEqual(partial_sum["decision_rule"]["status"], "incomplete")
        self.assertFalse(partial_sum["decision_rule"]["complete"])
        self.assertIsNone(partial_sum["decision_rule"]["ship_broadcast_default"])

        # 2. Complete 36 tasks/arm where all 3 criteria pass -> ship_broadcast_default.
        def build_full(bc_fp_fail=0, bc_pr_fail=0, bc_tokens=1500, ls_tokens=2000):
            rows = []
            for idx, tid in enumerate(exp.FROZEN_TASK_IDS, 1):
                mech = tid.split("__")[1]
                for arm in exp.ARMS:
                    if arm == "broadcast":
                        fp = idx > bc_fp_fail
                        pr = idx > bc_pr_fail
                        toks = bc_tokens
                    elif arm == "langspan":
                        fp, pr, toks = True, True, ls_tokens
                    else:
                        fp, pr, toks = (arm != "worktrees"), True, 1800
                    rows.append(_synthetic_summary_row(idx, tid, mech, arm, fp, pr, total_tokens=toks))
            return exp.summarize_attempts(rows, bootstrap_resamples=200)

        ship = build_full(bc_fp_fail=2, bc_pr_fail=1, bc_tokens=1200, ls_tokens=2000)
        self.assertEqual(ship["decision_rule"]["status"], "ship_broadcast_default")
        self.assertTrue(ship["decision_rule"]["complete"])
        self.assertTrue(ship["decision_rule"]["ship_broadcast_default"])

        # 3. Fail Criterion 1 (2 fewer post-repair passing tasks out of 36 > 3pp / > 1 task).
        fail_c1 = build_full(bc_fp_fail=2, bc_pr_fail=2, bc_tokens=1200, ls_tokens=2000)
        self.assertEqual(fail_c1["decision_rule"]["status"], "keep_langspan_or_no_switch")
        self.assertFalse(fail_c1["decision_rule"]["ship_broadcast_default"])
        self.assertFalse(fail_c1["decision_rule"]["criteria"]["criterion_1_post_repair_within_3pp"]["met"])

        # 4. Fail Criterion 2 (6 discordant first-pass pairs favoring langspan: p = 0.03125 < 0.05 and >= 4).
        fail_c2 = build_full(bc_fp_fail=6, bc_pr_fail=0, bc_tokens=1200, ls_tokens=2000)
        self.assertFalse(fail_c2["decision_rule"]["ship_broadcast_default"])
        self.assertFalse(fail_c2["decision_rule"]["criteria"]["criterion_2_first_pass_not_worse"]["met"])

        # 5. Fail Criterion 3 (broadcast tokens/accepted >= langspan).
        fail_c3 = build_full(bc_fp_fail=0, bc_pr_fail=0, bc_tokens=2500, ls_tokens=2000)
        self.assertFalse(fail_c3["decision_rule"]["ship_broadcast_default"])
        self.assertFalse(fail_c3["decision_rule"]["criteria"]["criterion_3_fewer_tokens_per_accepted_task"]["met"])

    def test_decision_requires_every_frozen_live_pair_once(self):
        rows = [_synthetic_summary_row(k, tid, tid.split("__")[1], arm, True, True)
                for k, tid in enumerate(exp.FROZEN_TASK_IDS, 1) for arm in exp.ARMS]
        for change in ({"dry_run": True}, {"task_id": "unregistered"}):
            with self.subTest(change=change):
                result = exp.summarize_attempts([{**rows[0], **change}, *rows[1:]], bootstrap_resamples=20)
                self.assertFalse(result["decision_rule"]["complete"])
                self.assertIsNone(result["decision_rule"]["ship_broadcast_default"])

    def test_summarize_cli_writes_json_and_markdown_and_preserves_nulls(self):
        out = self.root / "sum-cli"
        out.mkdir()
        rows = [
            _synthetic_summary_row(1, "phone2numeric__rename", "rename", "worktrees", False, False,
                                   total_tokens=1000, cost_usd=None),
            _synthetic_summary_row(1, "phone2numeric__rename", "rename", "broadcast", True, True,
                                   total_tokens=800, cost_usd=0.04),
            _synthetic_summary_row(1, "phone2numeric__rename", "rename", "langspan", True, True,
                                   total_tokens=1200, cost_usd=0.06),
        ]
        for r in rows:
            exp.append_attempt_jsonl(out / "attempts.jsonl", r)

        done = _run_cli("summarize", "--out-dir", str(out), "--bootstrap-resamples", "200")
        self.assertEqual(done.returncode, exp.EXIT_OK, done.stdout + done.stderr)
        summary = json.loads((out / "summary.json").read_text(encoding="utf-8"))
        md = (out / "summary.md").read_text(encoding="utf-8")

        # Worktrees had 0 accepted tasks and null cost_usd -> quotients null / undefined.
        wt = summary["arms"]["worktrees"]
        self.assertEqual(wt["tasks_accepted"], 0)
        self.assertIsNone(wt["cost_usd_total"])
        self.assertIsNone(wt["tokens_per_accepted_task"])
        self.assertIsNone(wt["cost_usd_per_accepted_task"])
        self.assertIn("undefined", md)
        self.assertIn("`incomplete`", md)


class RealDjangoOptionalSmokeTests(unittest.TestCase):
    def test_real_django_standin_smoke_when_configured(self):
        django_git = os.environ.get("LANGSPAN_PREFLIGHT_DJANGO_GIT")
        stale_git = os.environ.get("LANGSPAN_PREFLIGHT_STALE_GIT")
        if not django_git or not stale_git:
            self.skipTest("set LANGSPAN_PREFLIGHT_DJANGO_GIT and LANGSPAN_PREFLIGHT_STALE_GIT to run")
        py = os.environ.get("LANGSPAN_PREFLIGHT_PYTHON", sys.executable)
        with tempfile.TemporaryDirectory(prefix="django-exp-real-smoke-") as tmp:
            out = Path(tmp).resolve() / "out"
            done = _run_cli(
                "run",
                "--upstream", stale_git,
                "--django", django_git,
                "--python", py,
                "--out-dir", str(out),
                "--agent", "standin",
                "--standin-mode", "pass",
                "--tasks", "phone2numeric__rename",
            )
            self.assertEqual(done.returncode, exp.EXIT_OK, done.stdout + done.stderr)
            rows = exp.load_attempts_jsonl(out / "attempts.jsonl")
            self.assertEqual(len(rows), 5)
            for r in rows:
                self.assertTrue(r["first_pass_passed"], r)
                self.assertEqual(r["tasks_accepted"], 2)


if __name__ == "__main__":
    unittest.main()
