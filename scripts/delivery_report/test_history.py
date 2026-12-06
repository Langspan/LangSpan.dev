import json
import sqlite3
import tempfile
import unittest
from pathlib import Path

from local import follower, read_attempts


class LocalHistory(unittest.TestCase):
    def test_checks_turns_queue_and_push_have_distinct_clocks(self):
        with tempfile.TemporaryDirectory() as root:
            state = Path(root)
            tree = "a" * 40
            key = f"gate-150-1-0-{tree}"
            events = [
                (100, dict(type="turn_queue_joined", waiter=dict(ticket="T"))),
                (130, dict(type="turn_taken", turn=dict(turn_id="T"))),
                (290, dict(type="check_recorded", check=dict(check_id=key, head_oid="H",
                           tree_oid=tree, name="land-gate", duration_ms=80))),
                (305, dict(type="landed", landing=dict(landing_id="L", commit_oid="H",
                           tree_oid=tree, check_id=key, rebased=[{"from": "S", "to": "H"}]))),
                (310, dict(type="turn_released", turn_id="T", attempts=[
                    dict(target_oid="B", commit_oid="H", result=dict(type="landed"))])),
            ]
            with sqlite3.connect(state / "state.sqlite3") as db:
                db.execute("CREATE TABLE events (seq INTEGER PRIMARY KEY, recorded_at_ms, event_json)")
                for at, event in events:
                    row = next((v for v in event.values() if isinstance(v, dict)), event)
                    row.update(workspace_id="W", onto="trunk")
                    db.execute("INSERT INTO events VALUES (NULL,?,?)", (at, json.dumps(event)))
            archive = state / "land-gate-W.runs" / key / "land-gate-W.log"
            archive.parent.mkdir(parents=True)
            archive.touch()
            attempts, identities = read_attempts(state, "W", "trunk", 0, 400)
            self.assertEqual(identities, {"H": "S"})
            self.assertEqual(len(attempts), 1)
            row = attempts[0]
            self.assertEqual([row[k] for k in ("queued", "taken", "gate_start", "gate_result",
                                               "push", "gate_execution_ms")], [100,130,150,290,305,80])
            archive.unlink()
            rows, _ = read_attempts(state, "W", "trunk", 0, 400)
            self.assertIsNone(rows[0].get("gate_start"))

    def test_follower_keeps_failed_attempt_and_counts_latest_once(self):
        with tempfile.TemporaryDirectory() as root:
            state = Path(root)
            (state / "runs").mkdir()
            for key, name in [(1, "failed"), (2, "synchronised")]:
                record = dict(run_id=str(key), state=name, at_ms=key * 100, candidate="C")
                (state / "runs" / f"{key}.json").write_text(json.dumps(record))
                (state / "state.json").write_text(json.dumps(record))
            self.assertEqual([r["id"] for r in follower(state, 300)], ["1", "2"])
            self.assertEqual([r["id"] for r in follower(state, 150)], ["1"])


if __name__ == "__main__":
    unittest.main()
