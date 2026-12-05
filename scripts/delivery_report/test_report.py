import unittest
from unittest.mock import patch

from hosted import runs
from report import verification_runs
from timeline import promotion, summarize


def job(name, minutes, *, queued=0, started=0, result="success", attempt=1):
    return dict(name=name, queued=queued, started=started, finished=minutes * 60_000,
                result=result, run=1, attempt=attempt, id=name + str(attempt))


class DeliveryTimes(unittest.TestCase):
    def test_rerun_keeps_original_dispatch_and_missing_creation_unknown(self):
        for created, dispatch, duration in [("1970-01-01T00:00:02Z", 1000, 6000),
                                             (None, None, None)]:
            with self.subTest(created=created):
                workflow = dict(id=5, head_sha="H", head_branch="trunk", event="push",
                                path="check.yml", run_attempt=2, created_at=created)
                def api(repository, path, paginate=False):
                    if path.startswith("actions/runs?"):
                        return [dict(workflow_runs=[workflow])]
                    if "/jobs?" not in path:
                        return dict(run_started_at="1970-01-01T00:00:06Z")
                    return [dict(jobs=[dict(id=7, head_sha="H", run_attempt=int(path.split("/")[4]),
                                name="Linux", created_at="1970-01-01T00:00:06Z",
                                started_at="1970-01-01T00:00:07Z", completed_at="1970-01-01T00:00:08Z",
                                conclusion="failure")])]
                with patch("hosted.api", api):
                    attempts = runs("example/project", "H", "trunk", "push", 9000)
                rows = verification_runs({"verifier": "Linux"}, attempts, [],
                                         [dict(head="H", receipt="L", push=1000)])
                self.assertEqual([r["push_to_dispatch_ms"] for r in rows], [dispatch, dispatch])
                self.assertEqual([r["workflow_creation_to_verdict_ms"] for r in rows], [duration, duration])

    def test_overlapping_checks_and_stopped_follower(self):
        checks = [job("local", 8), job("Linux", 11), job("other", 9)]
        merged = 11 * 60_000 + 21_311_000
        row = promotion(["local", "Linux", "other"], checks, 0, merged, merged)
        self.assertEqual(row["eligible"], 660_000)
        self.assertEqual(row["last_requirement"], ["Linux"])
        self.assertEqual(row["exclusive_ms"], 120_000)
        self.assertEqual(row["green_to_merge_ms"], 21_311_000)

    def test_runner_queue_execution_and_censored_merge(self):
        checks = [job("Linux", 11, queued=5_000, started=60_000)]
        row = promotion(["Linux"], checks, 0, 900_000, 720_000)
        self.assertEqual(row["jobs"][0]["runner_wait_ms"], 55_000)
        self.assertEqual(row["jobs"][0]["execution_ms"], 600_000)
        self.assertIsNone(row["green_to_merge_ms"])
        self.assertEqual(row["green_wait_observed_ms"], 60_000)

    def test_missing_failed_and_future_evidence_cannot_make_a_snapshot_eligible(self):
        for checks in ([], [job("Linux", 7, result="failure")], [job("Linux", 13)]):
            with self.subTest(checks=checks):
                row = promotion(["Linux"], checks, 0, None, 720_000)
                self.assertIsNone(row["eligible"])
                self.assertEqual(row["last_requirement"], ["Linux"])

    def test_rerun_reopens_a_requirement_and_tied_finishes_have_no_exclusive_wait(self):
        checks = [job("Linux", 5), job("Linux", 11, queued=360_000, started=370_000,
                                     attempt=2), job("local", 11)]
        row = promotion(["Linux", "local"], checks, 0, None, 720_000)
        self.assertEqual(len(row["jobs"]), 3)
        self.assertEqual(row["last_requirement"], ["Linux", "local"])
        self.assertEqual(row["exclusive_ms"], 0)

    def test_unknown_timestamps_stay_in_the_sample(self):
        self.assertEqual(summarize([None, 10, 20, None]),
                         dict(median_ms=15, known=2, unknown=2))

    def test_review_can_be_last_after_checks_and_closed_pr_stops_accruing_wait(self):
        row = promotion(["Linux"], [job("Linux", 8)], 0, None, 1_000_000,
                        closed=900_000, review_gates={"approval": 700_000})
        self.assertEqual(row["last_requirement"], ["approval"])
        self.assertEqual(row["eligible"], 700_000)
        self.assertEqual(row["exclusive_ms"], 220_000)
        self.assertEqual(row["green_wait_observed_ms"], 420_000)
        self.assertIsNone(row["green_to_merge_ms"])

    def test_a_check_finishing_after_a_manual_merge_cannot_explain_that_merge(self):
        row = promotion(["Linux"], [job("Linux", 15)], 0, 600_000, 1_000_000)
        self.assertIsNone(row["eligible"])
        self.assertIsNone(row["green_to_merge_ms"])
        self.assertEqual(row["unmet"], ["Linux"])
        self.assertEqual(row["jobs"][0]["finished"], 900_000)


if __name__ == "__main__":
    unittest.main()
