"""The rework benchmark file against the trial records it was built from
(issue #847). Reads the retained records under docs/evidence/k1-rework:
no process, no model."""

import copy
import json
import unittest
from pathlib import Path

import driver
import matrix
import rework

ROOT = Path(__file__).resolve().parents[2]
FILE = ROOT / "benchmarks" / "coordination" / "results" / "rework-v1.json"


def retained():
    published = json.loads(FILE.read_text(encoding="utf-8"))
    named, missing = matrix.read_trials([ROOT / published["evidence"] / "trials"])
    return published, [record for _, record in named], missing


class ReworkFile(unittest.TestCase):
    def test_the_file_validates_and_equals_the_summary_of_its_records(self):
        published, records, missing = retained()
        self.assertEqual(missing, [])
        driver.validate(published, rework.load_schema(), where="benchmark file")
        self.assertEqual(rework.build(records, published["hardware"], published["evidence"]), published)
        # Every figure is the summary's own, for the host's arm beside worktrees.
        groups = {group["arm"]: group for group in driver.summarize(records)}
        for host in published["hosts"]:
            found = groups[host["arm"]]["rework"]
            self.assertEqual((host["adapted"], host["avoided_per_adapted"], host["by_outcome"]),
                             (found["adapted"], found["avoided_per_adapted"], found["by_outcome"]))

    def test_the_file_names_only_the_hosts_its_records_ran(self):
        published, records, _ = retained()
        self.assertEqual({host["host"] for host in published["hosts"]},
                         {r["agent"] for r in records if r["arm"] in driver.LANGSPAN_ARMS})
        self.assertNotIn("codex", {host["host"] for host in published["hosts"]})

    def test_records_of_two_conditions_are_refused(self):
        _, records, _ = retained()
        other = copy.deepcopy(records[0])
        other["sessions"] = 5
        with self.assertRaisesRegex(ValueError, "2 conditions"):
            rework.build(records + [other], "a machine", "docs/evidence/k1-rework")

    def test_without_a_worktrees_arm_there_is_no_figure_to_write(self):
        _, records, _ = retained()
        with self.assertRaisesRegex(ValueError, "no arm with LangSpan ran beside a worktrees arm"):
            rework.build([r for r in records if r["arm"] != "worktrees"], "a machine", "docs/evidence/k1-rework")

    def test_a_figure_is_null_when_nothing_was_adapted(self):
        _, records, _ = retained()
        changed = copy.deepcopy(records)
        for record in changed:
            outcomes = (record.get("refusals") or {}).get("outcomes")
            if isinstance(outcomes, dict):
                outcomes["retried_unchanged"] = outcomes.get("retried_unchanged", 0) + outcomes.pop("adapted", 0)
        for host in rework.build(changed, "a machine", "docs/evidence/k1-rework")["hosts"]:
            self.assertEqual((host["adapted"], host["avoided_per_adapted"]), (0, None))


if __name__ == "__main__":
    unittest.main()
