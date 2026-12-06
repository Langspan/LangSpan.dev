import json
from pathlib import Path
import pytest

from usage import account

RECORDED = Path(__file__).resolve().parents[1] / "testdata/codex/session.jsonl"


def events(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def test_recorded_cache_and_reasoning_are_subsets():
    report = account([events(RECORDED)])
    assert report["input"] == 154441
    assert report["cached_input"] == 135168
    assert report["output"] == 1064
    assert report["total"] == 155505
    assert report["usd"] is None
    assert report["complete"]


def test_estimate_replays_all_five_recorded_threads():
    directory = RECORDED.parents[4] / "docs/evidence/k1-codex/trials"
    assert account([events(p) for p in directory.rglob("agent-*.stdout")])["total"] == 722170


def test_incomplete_turn_keeps_spend_and_marks_gap():
    report = account([events(RECORDED) + [{"type": "turn.started"}, {"type": "turn.failed"}]])
    assert report["total"] == 155505
    assert not report["complete"]


def test_duplicate_thread_is_rejected():
    with pytest.raises(ValueError, match="duplicate"):
        account([events(RECORDED), events(RECORDED)])


def test_cumulative_snapshots_are_not_added():
    records = events(Path(__file__).with_name("rollout-usage.jsonl"))
    report = account([records])
    last = records[-1]["payload"]["info"]["total_token_usage"]
    assert report["total"] == last["total_tokens"]
    assert report["cached_input"] == last["cached_input_tokens"]
    assert not report["complete"]


def test_later_completed_task_without_its_own_meter_stays_unknown():
    records = events(Path(__file__).with_name("rollout-usage.jsonl"))
    for state in ("task_complete", "task_started", "task_complete"):
        records.append({"type": "event_msg", "payload": {"type": state}})
    assert not account([records])["complete"]


@pytest.mark.parametrize("usage", [{}, {"input_tokens": 4, "cached_input_tokens": 5, "output_tokens": 0}])
def test_invalid_usage_cannot_close_a_turn(usage):
    records = events(RECORDED)
    records[-1]["usage"] = usage
    with pytest.raises(ValueError):
        account([records])
