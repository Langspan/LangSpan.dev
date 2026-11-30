"""Tests of told_first.py on event logs built here, in the coordinator's
shape: no run. One test writes a trial directory whose setup failed."""

import json
import tempfile
import unittest
from pathlib import Path

from told_first import told_first, trial


def log(*events):
    return [{"seq": seq, "event": event} for seq, event in enumerate(events, 1)]


def change(notice_id, dependents=(), by="changer", path="shelf/dates.py"):
    return {"type": "interface_changed", "notice": {
        "notice_id": notice_id, "workspace_id": "bench-s1", "path": path,
        "dependents": list(dependents), "by_session": by}}


def found(notice_id, path, workspace="bench-s2"):
    return {"type": "interface_dependents_found", "notice_workspace_id": "bench-s1", "notice_id": notice_id,
            "files": [{"workspace_id": workspace, "path": path}]}


def told(notice_id, via, session="dependent"):
    return {"type": "interface_notices_told", "session_id": session, "notice_ids": [notice_id], "via": via}


def write(path, session="dependent", workspace="bench-s2"):
    return {"type": "lease_granted", "lease": {"session_id": session, "workspace_id": workspace, "paths": [path]}}


class ToldFirstTests(unittest.TestCase):
    def test_a_briefing_before_the_write_is_told_first(self):
        first, held = told_first(log(change("n1"), found("n1", "left.py"), told("n1", "briefing"), write("left.py")))
        self.assertTrue(first["dependent"]["told_first"])
        self.assertEqual(first["dependent"]["notices"][0]["told"], (3, "briefing"))
        self.assertEqual(held, {"dependent": 0})

    def test_a_hold_is_told_first_and_counted(self):
        first, held = told_first(log(change("n1"), found("n1", "left.py"), told("n1", "admission"), write("left.py")))
        self.assertTrue(first["dependent"]["told_first"])
        self.assertEqual(held, {"dependent": 1})

    def test_an_alert_counts_before_the_lease_and_not_after_it(self):
        alerted = {"type": "interface_alerted", "session_id": "dependent", "notice_ids": ["n1"]}
        first, _ = told_first(log(change("n1"), found("n1", "left.py"), write("left.py"), alerted))
        self.assertFalse(first["dependent"]["told_first"])
        first, _ = told_first(log(change("n1"), found("n1", "left.py"), alerted, write("left.py")))
        self.assertEqual(first["dependent"]["notices"][0]["told"], (3, "alert"))
        self.assertTrue(first["dependent"]["told_first"])

    def test_a_write_before_its_file_was_listed_is_a_miss(self):
        first, _ = told_first(log(change("n1"), write("left.py"), found("n1", "left.py"), told("n1", "briefing")))
        self.assertFalse(first["dependent"]["told_first"])
        self.assertEqual(first["dependent"]["write_seq"], 2)

    def test_only_the_first_write_after_the_change_counts(self):
        first, _ = told_first(log(write("left.py"), change("n1"), found("n1", "left.py"),
                                  write("left.py"), told("n1", "briefing"), write("left.py")))
        self.assertEqual(first["dependent"]["write_seq"], 4)
        self.assertFalse(first["dependent"]["told_first"])

    def test_writes_only_before_the_change_are_out_of_scope(self):
        first, _ = told_first(log(write("left.py"), change("n1"), found("n1", "left.py")))
        self.assertEqual(first, {})

    def test_the_newest_notice_of_a_file_must_be_told(self):
        first, _ = told_first(log(change("n1"), found("n1", "left.py"), told("n1", "briefing"),
                                  change("n2"), write("left.py")))
        self.assertFalse(first["dependent"]["told_first"])
        self.assertEqual([n["notice_id"] for n in first["dependent"]["notices"]], ["n2"])

    def test_another_changers_notice_of_the_file_must_be_told_too(self):
        first, _ = told_first(log(change("n1"), found("n1", "left.py"), change("n2", by="other"),
                                  found("n2", "left.py"), told("n1", "briefing"), write("left.py")))
        self.assertFalse(first["dependent"]["told_first"])
        self.assertEqual(len(first["dependent"]["notices"]), 2)

    def test_the_changers_own_writes_and_unlisted_files_are_not_counted(self):
        first, _ = told_first(log(change("n1", dependents=["shelf/orders.py"]),
                                  write("shelf/orders.py", session="changer", workspace="bench-s1"),
                                  write("notes/s2.md")))
        self.assertEqual(first, {})

    def test_a_trial_whose_setup_failed_is_listed_without_sessions(self):
        with tempfile.TemporaryDirectory() as base:
            directory = Path(base) / "private_decision-n2-s1-langspan"
            directory.mkdir()
            (directory / "record.json").write_text(json.dumps({"status": "setup_failed"}), encoding="utf-8")
            self.assertEqual(trial(directory), {"trial": directory.name, "status": "setup_failed", "sessions": []})


if __name__ == "__main__":
    unittest.main()
