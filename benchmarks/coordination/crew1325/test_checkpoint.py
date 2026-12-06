import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from arms import arm
from campaign import Campaign
from checkpoint import attempts, coordinator_events, host_settings, prompt


def test_rehearse_two_pairs_with_one_repair_per_slot(tmp_path):
    book = Campaign.create(tmp_path, "1"*40, "2"*40)
    fixture = Path(__file__).resolve().parents[1] / "testdata/codex/session.jsonl"
    usage = json.loads(fixture.read_text().splitlines()[-1])["usage"]
    calls = []

    def stub(repo, env, text, seconds, log, lead):
        calls.append((text, seconds, lead))
        log.write_text(json.dumps({"type": "thread.started", "thread_id": "lead"}) + "\n")
        sessions = Path(env["CODEX_HOME"]) / "sessions"
        sessions.mkdir(parents=True, exist_ok=True)
        for thread in ("lead", "worker1", "worker2", "worker3"):
            count = 2 if lead == thread else 1
            records = [
                {"type": "session_meta", "payload": {"id": thread}},
                {"type": "turn_context", "payload": {"model": "gpt-6.2-sol", "effort": "medium"}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {
                    "total_token_usage": {key: value * count for key, value in usage.items()}}}},
                {"type": "event_msg", "payload": {"type": "task_complete"}},
            ]
            (sessions / (thread + ".jsonl")).write_text("\n".join(map(json.dumps, records)))
        return 0

    for name, bundle in zip("ABBA", "IISS"):
        calls.clear()
        row = book.start()
        assert (row["arm"], row["bundle"]) == (name, bundle)
        evidence = tmp_path / str(row["slot"])
        evidence.mkdir()
        with arm(name, os.environ.get("LANGSPAN_BENCH_LANGSPAN")) as (repo, env, receipt):
            result = attempts(row, repo, env, evidence, book, stub)
            if name == "B":
                coordinator_events(repo, env, evidence / "events.jsonl")
                assert (evidence / "events.jsonl").stat().st_size > 0
        assert result == "failed" and receipt["reset"]
        assert len(calls) == 2
        assert calls[0] == (prompt(bundle), 1200, None)
        assert calls[1][1:] == (600, "lead")
        assert bundle + "2" in calls[1][0]
        for phase in ("first", "repair"):
            assert not json.loads((evidence / (phase + ".json")).read_text())["combined"]
            assert (evidence / (phase + ".bundle")).stat().st_size > 0
        assert book.status()["slots"][-1]["repair"] == 155505
        book.close(row["slot"], result, 5 * 155505, "fixture")
    assert book.status()["checkpoint"] == "review"
    assert book.status()["spent"] == 20 * 155505


@pytest.mark.skipif(not shutil.which("codex"), reason="requires the Codex sandbox command")
@pytest.mark.parametrize("name", ["A", "B"])
def test_host_can_commit_and_only_installed_arm_reaches_its_coordinator(name, tmp_path):
    with arm(name, os.environ.get("LANGSPAN_BENCH_LANGSPAN")) as (repo, env, receipt):
        home = Path(env["CODEX_HOME"])
        home.mkdir(exist_ok=True)
        config = home / "config.toml"
        original = config.read_text() if config.exists() else ""
        config.write_text(host_settings(repo, env, tmp_path) + original)
        protected = tmp_path / "oracle"
        protected.write_text("independent")
        def sandbox(*command):
            return subprocess.run(["codex", "sandbox", "--", *command], cwd=repo, env=env,
                                  capture_output=True, timeout=20)
        assert sandbox("cat", str(protected)).returncode != 0
        assert sandbox("git", "commit", "--allow-empty", "-qm", "probe").returncode == 0
        assert (sandbox("langspan", "status").returncode == 0) == (name == "B")
