import json
from pathlib import Path
import unittest

from usage import account

RECORDED = Path(__file__).resolve().parents[1] / "testdata/codex/session.jsonl"


def events(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


class UsageTests(unittest.TestCase):
    def test_recorded_cache_and_reasoning_are_subsets(self):
        report = account([events(RECORDED)])
        self.assertEqual(report["input"], 154441)
        self.assertEqual(report["cached_input"], 135168)
        self.assertEqual(report["output"], 1064)
        self.assertEqual(report["total"], 155505)
        self.assertIsNone(report["usd"])
        self.assertTrue(report["complete"])

    def test_estimate_replays_all_five_recorded_threads(self):
        directory = RECORDED.parents[4] / "docs/evidence/k1-codex/trials"
        self.assertEqual(account([events(p) for p in directory.rglob("agent-*.stdout")])["total"], 722170)

    def test_incomplete_turn_keeps_spend_and_marks_gap(self):
        report = account([events(RECORDED) + [{"type": "turn.started"}, {"type": "turn.failed"}]])
        self.assertEqual(report["total"], 155505)
        self.assertFalse(report["complete"])

    def test_duplicate_thread_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "duplicate"):
            account([events(RECORDED), events(RECORDED)])

    def test_cumulative_snapshots_are_not_added(self):
        records = events(Path(__file__).with_name("rollout-usage.jsonl"))
        report = account([records])
        last = records[-1]["payload"]["info"]["total_token_usage"]
        self.assertEqual(report["total"], last["total_tokens"])
        self.assertEqual(report["cached_input"], last["cached_input_tokens"])
        self.assertFalse(report["complete"])

    def test_later_completed_task_without_its_own_meter_stays_unknown(self):
        records = events(Path(__file__).with_name("rollout-usage.jsonl"))
        for state in ("task_complete", "task_started", "task_complete"):
            records.append({"type": "event_msg", "payload": {"type": state}})
        self.assertFalse(account([records])["complete"])

    def test_invalid_usage_cannot_close_a_turn_missing(self):
        self.invalid_usage_cannot_close_a_turn({})

    def test_invalid_usage_cannot_close_a_turn_excess_cached_input(self):
        self.invalid_usage_cannot_close_a_turn({"input_tokens": 4, "cached_input_tokens": 5, "output_tokens": 0})

    def invalid_usage_cannot_close_a_turn(self, usage):
        records = events(RECORDED)
        records[-1]["usage"] = usage
        with self.assertRaises(ValueError):
            account([records])
