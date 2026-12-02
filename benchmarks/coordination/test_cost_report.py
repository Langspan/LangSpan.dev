"""Cost per accepted change and throughput report tests (issue #973).

Reads recorded v10 fixtures under testdata/cost-report (covering accepted,
repaired, failed and abandoned changes) and the retained records under
docs/evidence/k1-rework and docs/evidence/k1-codex. No model runs.
"""

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import cost_report
import driver

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FIXTURES = HERE / "testdata" / "cost-report"
K1_REWORK = ROOT / "docs" / "evidence" / "k1-rework" / "trials"
K1_CODEX = ROOT / "docs" / "evidence" / "k1-codex" / "trials"


def _parse_markdown_table(text, heading):
    """Return list of dicts for the Markdown table immediately under HEADING."""
    lines = text.splitlines()
    start = next(i for i, line in enumerate(lines) if line.strip() == heading)
    header_idx = next(i for i in range(start + 1, len(lines)) if lines[i].startswith("|"))
    columns = [col.strip() for col in lines[header_idx].strip("|").split("|")]
    rows = []
    for line in lines[header_idx + 2:]:
        if not line.startswith("|"):
            break
        cells = [cell.strip() for cell in line.strip("|").split("|")]
        rows.append(dict(zip(columns, cells)))
    return rows


class CostReportFixtures(unittest.TestCase):
    def test_recorded_fixtures_validate_against_run_record_schema(self):
        schema = driver.load_schema()
        loaded, missing = cost_report.read_trials([FIXTURES])
        self.assertEqual(missing, [])
        self.assertEqual(len(loaded), 5)
        for item in loaded:
            with self.subTest(trial=item["name"]):
                driver.validate(item["record"], schema, where=item["name"])
                self.assertIsNotNone(item["costs"])

    def test_failed_abandoned_and_repaired_changes_stay_in_rows_and_charge_their_arms(self):
        loaded, missing = cost_report.read_trials([FIXTURES])
        analysis = cost_report.analyze(loaded, missing)
        markdown = cost_report.render_markdown(analysis)

        # Every recorded change stays in the per-change table with its disposition.
        changes = {(c["trial"], c["session"]): c for c in analysis["changes"]}
        self.assertEqual(len(changes), 10)

        repaired = changes[("discovered_change-n2-s1-worktrees", 2)]
        self.assertEqual(repaired["outcome"], "repaired")
        self.assertEqual((repaired["reached_first_pass"], repaired["accepted_first_pass"]), (True, False))
        self.assertEqual((repaired["reached_post_repair"], repaired["accepted_post_repair"]), (True, True))

        failed = changes[("discovered_change-n2-s2-worktrees", 2)]
        self.assertEqual(failed["outcome"], "failed")
        self.assertEqual((failed["reached_first_pass"], failed["accepted_first_pass"]), (True, False))
        self.assertEqual((failed["reached_post_repair"], failed["accepted_post_repair"]), (True, False))

        abandoned = changes[("discovered_change-n2-s2-shared", 2)]
        self.assertEqual(abandoned["outcome"], "abandoned")
        self.assertEqual((abandoned["reached_first_pass"], abandoned["accepted_first_pass"]), (False, False))
        self.assertEqual((abandoned["reached_post_repair"], abandoned["accepted_post_repair"]), (False, False))
        self.assertEqual(abandoned["abandoned_work"], 1)
        self.assertEqual(abandoned["human_interventions"], 1)

        # Per-arm totals and cost per accepted change, each charged only to its arm.
        arms = {row["arm"]: row for row in analysis["arms"]}
        self.assertEqual(list(arms), ["worktrees", "langspan", "shared"])

        wt = arms["worktrees"]
        self.assertEqual((wt["trials"], wt["changes_total"]), (2, 4))
        self.assertEqual((wt["first_pass_accepted"], wt["repaired_changes"], wt["accepted_changes"]), (2, 1, 3))
        self.assertEqual((wt["failed_changes"], wt["abandoned_changes"]), (1, 0))
        self.assertEqual(wt["totals"], {
            "tokens": 500_000, "wall_s": 180.0, "installs": 6, "ci_minutes": 6.0,
            "retries": 3, "abandoned_work": 0, "human_interventions": 0, "queue_delay_s": 15.0,
        })
        self.assertAlmostEqual(wt["per_accepted_change"]["tokens"], 500_000 / 3)
        self.assertAlmostEqual(wt["per_accepted_change"]["wall_s"], 60.0)
        self.assertAlmostEqual(wt["per_accepted_change"]["installs"], 2.0)
        self.assertAlmostEqual(wt["per_accepted_change"]["ci_minutes"], 2.0)
        self.assertAlmostEqual(wt["per_accepted_change"]["retries"], 1.0)
        self.assertAlmostEqual(wt["per_accepted_change"]["queue_delay_s"], 5.0)
        self.assertAlmostEqual(wt["accepted_per_million_tokens"], 6.0)
        self.assertAlmostEqual(wt["accepted_per_hour"], 60.0)
        self.assertEqual(wt["missing"], [])

        ls = arms["langspan"]
        self.assertEqual((ls["first_pass_accepted"], ls["repaired_changes"], ls["accepted_changes"]), (4, 0, 4))
        self.assertEqual((ls["failed_changes"], ls["abandoned_changes"]), (0, 0))
        self.assertEqual(ls["totals"], {
            "tokens": 400_000, "wall_s": 100.0, "installs": 4, "ci_minutes": 3.0,
            "retries": 0, "abandoned_work": 0, "human_interventions": 0, "queue_delay_s": 4.0,
        })
        self.assertAlmostEqual(ls["per_accepted_change"]["tokens"], 100_000.0)
        self.assertAlmostEqual(ls["per_accepted_change"]["wall_s"], 25.0)
        self.assertAlmostEqual(ls["per_accepted_change"]["ci_minutes"], 0.75)
        self.assertAlmostEqual(ls["accepted_per_million_tokens"], 10.0)
        self.assertAlmostEqual(ls["accepted_per_hour"], 144.0)

        sh = arms["shared"]
        self.assertEqual((sh["first_pass_accepted"], sh["repaired_changes"], sh["accepted_changes"]), (1, 0, 1))
        self.assertEqual((sh["failed_changes"], sh["abandoned_changes"]), (0, 1))
        self.assertEqual(sh["totals"], {
            "tokens": 250_000, "wall_s": 120.0, "installs": 1, "ci_minutes": 2.0,
            "retries": 1, "abandoned_work": 1, "human_interventions": 1, "queue_delay_s": 12.0,
        })
        self.assertAlmostEqual(sh["per_accepted_change"]["tokens"], 250_000.0)
        self.assertAlmostEqual(sh["per_accepted_change"]["abandoned_work"], 1.0)
        self.assertAlmostEqual(sh["per_accepted_change"]["human_interventions"], 1.0)
        self.assertAlmostEqual(sh["accepted_per_million_tokens"], 4.0)
        self.assertAlmostEqual(sh["accepted_per_hour"], 30.0)

        # Markdown tables render every required section and no dollar price or savings %.
        arm_rows = {row["Arm"]: row for row in _parse_markdown_table(markdown, "## Per arm")}
        self.assertEqual(arm_rows["worktrees"]["Tokens / accepted"], "166,667")
        self.assertEqual(arm_rows["worktrees"]["Accepted / 1M tokens"], "6.00")
        self.assertEqual(arm_rows["worktrees"]["Accepted / hour"], "60.00")
        self.assertEqual(arm_rows["shared"]["Abandoned work / accepted"], "1")
        self.assertEqual(arm_rows["shared"]["Human interventions / accepted"], "1")

        change_rows = {(row["Trial"], row["Session"]): row for row in _parse_markdown_table(markdown, "## Changes")}
        self.assertEqual(change_rows[("discovered_change-n2-s1-worktrees", "2")]["Outcome"], "repaired")
        self.assertEqual(change_rows[("discovered_change-n2-s2-worktrees", "2")]["Outcome"], "failed")
        self.assertEqual(change_rows[("discovered_change-n2-s2-shared", "2")]["Outcome"], "abandoned")
        self.assertNotIn("$", markdown)
        self.assertNotIn("%", markdown)

    def test_paired_outcomes_compare_first_pass_and_post_repair_by_seed(self):
        loaded, missing = cost_report.read_trials([FIXTURES])
        analysis = cost_report.analyze(loaded, missing)
        by_seed = {pair["seed"]: pair for pair in analysis["paired"]}
        self.assertEqual(sorted(by_seed), [1, 2])

        # Seed 1: worktrees repaired from 1 of 2 (60s) to 2 of 2 (90s); shared missing.
        seed1 = by_seed[1]
        self.assertEqual(seed1["missing_arms"], ["shared"])
        self.assertEqual(seed1["arms"]["worktrees"]["first_pass_verdict"], "failed")
        self.assertEqual(seed1["arms"]["worktrees"]["first_pass_accepted"], 1)
        self.assertEqual(seed1["arms"]["worktrees"]["first_pass_wall_s"], 60.0)
        self.assertEqual(seed1["arms"]["worktrees"]["post_repair_verdict"], "passed")
        self.assertEqual(seed1["arms"]["worktrees"]["final_accepted"], 2)
        self.assertEqual(seed1["arms"]["worktrees"]["wall_s"], 90.0)
        self.assertEqual(seed1["arms"]["langspan"]["first_pass_verdict"], "passed")
        self.assertEqual(seed1["arms"]["langspan"]["wall_s"], 50.0)

        # Seed 2: all three arms present, including failed repair and timed_out abandoned work.
        seed2 = by_seed[2]
        self.assertEqual(seed2["missing_arms"], [])
        self.assertEqual(seed2["arms"]["worktrees"]["post_repair_verdict"], "failed")
        self.assertEqual(seed2["arms"]["shared"]["status"], "timed_out")
        self.assertEqual(seed2["arms"]["shared"]["human_interventions"], 1)


class CostReportEdgeCases(unittest.TestCase):
    def _base_loaded(self):
        loaded, _ = cost_report.read_trials([FIXTURES])
        return {item["name"]: item for item in loaded}

    def test_zero_accepted_changes_publishes_total_cost_and_undefined_quotient(self):
        items = self._base_loaded()
        failed_trial = copy.deepcopy(items["discovered_change-n2-s2-worktrees"])
        for task in failed_trial["record"]["tasks"]:
            task["completed"] = False
            task["accepted"] = False
        failed_trial["record"]["tasks_accepted"] = 0
        failed_trial["record"]["repair"]["tasks_accepted"] = 0
        failed_trial["record"]["cost"]["tasks_accepted"] = 0
        for task in failed_trial["repair_oracle"]["tasks"]:
            task["completed"] = False
            task["accepted"] = False

        analysis = cost_report.analyze([failed_trial])
        arm = analysis["arms"][0]
        self.assertEqual(arm["accepted_changes"], 0)
        self.assertEqual(arm["failed_changes"], 2)
        self.assertEqual(arm["totals"]["tokens"], 250_000)
        self.assertEqual(arm["totals"]["wall_s"], 90.0)
        for line in cost_report.COST_LINES:
            self.assertIsNone(arm["per_accepted_change"][line])
        self.assertEqual(arm["accepted_per_million_tokens"], 0.0)
        self.assertEqual(arm["accepted_per_hour"], 0.0)

        markdown = cost_report.render_markdown(analysis)
        row = _parse_markdown_table(markdown, "## Per arm")[0]
        self.assertEqual(row["Final accepted"], "0 of 2")
        self.assertEqual(row["Tokens total"], "250,000")
        self.assertEqual(row["Tokens / accepted"], "undefined")
        self.assertEqual(row["Wall (s) / accepted"], "undefined")
        self.assertEqual(row["Installs / accepted"], "undefined")
        self.assertEqual(row["Accepted / 1M tokens"], "0.00")
        self.assertEqual(row["Accepted / hour"], "0.00")

    def test_mixed_timed_out_trial_separates_failed_sibling_from_abandoned_session(self):
        items = self._base_loaded()
        mixed = copy.deepcopy(items["discovered_change-n2-s2-shared"])
        # Session 1 ran to completion and merged, but failed acceptance -> failed, not abandoned.
        mixed["record"]["tasks"][0]["completed"] = False
        mixed["record"]["tasks"][0]["accepted"] = False
        mixed["record"]["tasks_accepted"] = 0
        mixed["record"]["cost"]["tasks_accepted"] = 0
        mixed["costs"] = None

        analysis = cost_report.analyze([mixed])
        by_session = {c["session"]: c for c in analysis["changes"]}
        self.assertEqual(by_session[1]["outcome"], "failed")
        self.assertEqual(by_session[2]["outcome"], "abandoned")
        self.assertEqual(analysis["trials"][0]["abandoned_work"], 1)

    def test_partial_missing_measurement_makes_only_that_cost_line_unknown(self):
        loaded, _ = cost_report.read_trials([FIXTURES])
        modified = copy.deepcopy(loaded)
        for item in modified:
            if item["name"] == "discovered_change-n2-s2-worktrees":
                item["record"]["tokens"]["total"] = None
                item["record"]["cost"]["run"]["tokens"] = None
                item["costs"]["ci_minutes"] = None
                item["costs"]["tasks"][0]["ci_minutes"] = None

        analysis = cost_report.analyze(modified)
        wt = next(arm for arm in analysis["arms"] if arm["arm"] == "worktrees")
        self.assertIsNone(wt["totals"]["tokens"])
        self.assertIsNone(wt["per_accepted_change"]["tokens"])
        self.assertIsNone(wt["accepted_per_million_tokens"])
        self.assertIsNone(wt["totals"]["ci_minutes"])
        # Other cost lines remain measured and reported.
        self.assertEqual(wt["totals"]["wall_s"], 180.0)
        self.assertAlmostEqual(wt["accepted_per_hour"], 60.0)
        self.assertEqual(wt["totals"]["installs"], 6)
        self.assertEqual(wt["missing"], ["tokens", "ci_minutes"])

    def test_retained_evidence_without_costs_sidecar_marks_unmeasured_lines_unknown(self):
        loaded, missing = cost_report.read_trials([K1_REWORK, K1_CODEX])
        self.assertEqual(missing, [])
        self.assertEqual(len(loaded), 22)
        analysis = cost_report.analyze(loaded, missing)
        markdown = cost_report.render_markdown(analysis)
        # Multiple conditions exist (same_file_edits and private_decision).
        self.assertIn("## Per arm by condition", markdown)

        rework_wt = next(a for a in analysis["arms"] if (a["agent"], a["arm"]) == ("claude-code", "worktrees"))
        self.assertEqual(rework_wt["accepted_changes"], 20)
        self.assertIsNotNone(rework_wt["totals"]["tokens"])
        self.assertIsNotNone(rework_wt["totals"]["wall_s"])
        for unmeasured in ("installs", "ci_minutes", "retries", "human_interventions", "queue_delay_s"):
            self.assertIsNone(rework_wt["totals"][unmeasured])
            self.assertIn(unmeasured, rework_wt["missing"])

        rework_ls = next(a for a in analysis["arms"] if (a["agent"], a["arm"]) == ("claude-code", "langspan_shared"))
        self.assertEqual(rework_ls["totals"]["retries"], 0)
        self.assertIsNone(rework_ls["totals"]["installs"])

    def test_dry_run_notice_is_printed_when_any_trial_is_dry_run(self):
        items = self._base_loaded()
        dry = copy.deepcopy(items["discovered_change-n2-s1-langspan"])
        dry["record"]["dry_run"] = True
        dry["record"]["agent"] = "standin"
        markdown = cost_report.render_markdown(cost_report.analyze([dry]))
        self.assertIn("Dry run: 1 of 1 trials used the stand-in agent", markdown)

    def test_per_task_costs_sum_with_repair_and_stay_unknown_when_repair_cost_missing(self):
        items = self._base_loaded()
        trial = copy.deepcopy(items["discovered_change-n2-s1-worktrees"])
        # Drop top-level installs and ci_minutes; keep per-task + repair values.
        trial["costs"].pop("installs")
        trial["costs"].pop("ci_minutes")
        trial["costs"]["repair"].pop("ci_minutes")
        analysis = cost_report.analyze([trial])
        row = analysis["trials"][0]
        # Installs summed from tasks (1 + 1) + repair (1) = 3.
        self.assertEqual(row["installs"], 3)
        # Repair ran without a recorded repair ci_minutes -> trial ci_minutes stays unknown.
        self.assertIsNone(row["ci_minutes"])
        self.assertIn("ci_minutes", row["missing"])

    def test_unmerged_change_does_not_count_as_accepted_even_if_oracle_marked_accepted(self):
        items = self._base_loaded()
        trial = copy.deepcopy(items["discovered_change-n2-s1-langspan"])
        trial["record"]["tasks"][1]["merged"] = False
        trial["record"]["tasks"][1]["accepted"] = True
        analysis = cost_report.analyze([trial])
        s2 = next(c for c in analysis["changes"] if c["session"] == 2)
        self.assertFalse(s2["reached_first_pass"])
        self.assertFalse(s2["accepted_first_pass"])
        self.assertEqual(s2["outcome"], "failed")
        self.assertEqual(analysis["trials"][0]["final_accepted"], 1)

    def test_refused_trial_stays_in_rows_with_abandoned_changes_and_unknown_tokens(self):
        items = self._base_loaded()
        refused = copy.deepcopy(items["discovered_change-n2-s1-langspan"])
        refused["record"]["status"] = "refused"
        refused["record"]["elapsed_s"] = None
        refused["record"]["total_elapsed_s"] = 0.25
        refused["record"]["integrated_tests"] = "unknown"
        refused["record"]["tasks_accepted"] = None
        refused["record"]["tokens"] = {"status": "unknown", "total": None}
        refused["record"]["cost"]["run"]["tokens"] = None
        refused["record"]["cost"]["total"]["tokens"] = None
        refused["record"]["cost"]["tasks_accepted"] = None
        refused["record"]["repair"]["status"] = "not_run"
        for task in refused["record"]["tasks"]:
            task["process_status"] = None
            task["merged"] = False
            task["completed"] = None
            task["accepted"] = None
            task["tokens"] = None
            task["duration_ms"] = None
            task["pushes"] = None
        refused["costs"] = None
        analysis = cost_report.analyze([refused])
        row = analysis["trials"][0]
        self.assertEqual(row["status"], "refused")
        self.assertEqual(row["final_accepted"], 0)
        self.assertEqual(row["abandoned_changes"], 2)
        self.assertEqual(row["abandoned_work"], 2)
        self.assertEqual(row["wall_s"], 0.25)
        self.assertIsNone(row["tokens"])


class CostReportCLI(unittest.TestCase):
    def test_cli_writes_markdown_and_json_and_lists_missing_records(self):
        with tempfile.TemporaryDirectory(prefix="langspan-cost-report-") as scratch:
            root = Path(scratch)
            matrix_dir = root / "matrix"
            matrix_dir.mkdir()
            # Copy one fixture trial and add a directory without record.json plus a journaled missing trial.
            src = FIXTURES / "discovered_change-n2-s1-langspan"
            dst = matrix_dir / src.name
            dst.mkdir()
            (dst / "record.json").write_text((src / "record.json").read_text(encoding="utf-8"), encoding="utf-8")
            (dst / "costs.json").write_text((src / "costs.json").read_text(encoding="utf-8"), encoding="utf-8")
            (matrix_dir / "discovered_change-n2-s1-shared").mkdir()
            (matrix_dir / "matrix.jsonl").write_text(
                json.dumps({"trial": "discovered_change-n2-s1-langspan_shared", "outcome": "timed_out"}) + "\n",
                encoding="utf-8",
            )

            md_out = root / "report.md"
            done = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "cost_report.py"), str(matrix_dir), "--output", str(md_out)],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(done.returncode, 0, done.stderr)
            meta = json.loads(done.stdout)
            self.assertEqual((meta["trials"], meta["changes"], meta["without_record"]), (1, 2, 2))
            body = md_out.read_text(encoding="utf-8")
            self.assertIn("discovered_change-n2-s1-shared", body)
            self.assertIn("discovered_change-n2-s1-langspan_shared", body)

            json_out = root / "report.json"
            done_json = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "cost_report.py"), str(matrix_dir),
                 "--json", "--output", str(json_out)],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(done_json.returncode, 0, done_json.stderr)
            parsed = json.loads(json_out.read_text(encoding="utf-8"))
            self.assertEqual(parsed["missing_records"],
                             ["discovered_change-n2-s1-langspan_shared", "discovered_change-n2-s1-shared"])

    def test_cli_refuses_bad_schema_bad_costs_and_escaping_oracle_path(self):
        with tempfile.TemporaryDirectory(prefix="langspan-cost-report-err-") as scratch:
            root = Path(scratch)

            # Unsupported record schema version.
            old = root / "old" / "trial-1"
            old.mkdir(parents=True)
            (old / "record.json").write_text(json.dumps({"schema_version": 6}), encoding="utf-8")
            done = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "cost_report.py"), str(root / "old")],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(done.returncode, 2)
            self.assertIn("schema version 6", done.stderr)

            # Invalid costs.json (unknown key / negative number).
            bad_costs = root / "bad_costs"
            bad_costs.mkdir()
            src = FIXTURES / "discovered_change-n2-s1-langspan" / "record.json"
            (bad_costs / "record.json").write_text(src.read_text(encoding="utf-8"), encoding="utf-8")
            (bad_costs / "costs.json").write_text(json.dumps({"schema_version": 1, "installs": -1}), encoding="utf-8")
            done_costs = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "cost_report.py"), str(bad_costs)],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(done_costs.returncode, 2)
            self.assertIn("installs", done_costs.stderr)

            # Repair oracle path escaping the trial directory.
            escape = root / "escape"
            escape.mkdir()
            rec = json.loads((FIXTURES / "discovered_change-n2-s1-worktrees" / "record.json").read_text(encoding="utf-8"))
            rec["repair"]["evidence"]["oracle"] = "../../outside.json"
            (escape / "record.json").write_text(json.dumps(rec), encoding="utf-8")
            done_escape = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "cost_report.py"), str(escape)],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(done_escape.returncode, 2)
            self.assertIn("escapes", done_escape.stderr)


if __name__ == "__main__":
    unittest.main()
