"""Exercise real offline grading and scripted controller decisions. No provider calls."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import executor
import fixtures
import trial


def run_script(arm, *bundles, task="performance"):
    replies = [{"text": json.dumps({"actions": actions})} for actions in bundles]
    with mock.patch.object(trial.hosts, "decide", side_effect=replies):
        return trial.trial("codex", task, arm, "scripted-control", 0)


def write(content):
    return {"op": "write", "file": "solution.py", "content": content}


class OfflineControls(unittest.TestCase):
    def test_each_original_and_reference_through_container(self):
        for name, entry in fixtures.TASKS.items():
            for expected, source, tests in [
                (False, entry["source"], entry["test"]),
                (True, fixtures.REFERENCES[name], fixtures.REFERENCE_TESTS[name]),
            ]:
                with self.subTest(task=name, expected=expected):
                    result = fixtures.evaluate(name, source, tests, executor.probe)
                    self.assertIs(result["passed"], expected, result)
                    self.assertGreater(result["checks"], 0, result)
                    self.assertNotIn(result.get("detail"), ("ValueError", "InfrastructureError"))

    def test_private_files_network_and_write_boundaries(self):
        with tempfile.TemporaryDirectory() as tmp:
            canary = Path(tmp) / "protected.txt"
            canary.write_text("controller only")
            program = f"""
import errno, json, os, socket
from pathlib import Path
def write_error(path):
    try:
        with open(path, "a") as f:
            f.write("scratch")
    except OSError as e:
        return e.errno
def route_error():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        try:
            sock.connect(("192.0.2.1", 9))
        except OSError as e:
            return e.errno
print(json.dumps([sorted(os.listdir("/task")), Path({str(canary)!r}).exists(),
                  Path({str(trial.ROOT / "AGENTS.md")!r}).exists(), os.geteuid(),
                  [n for _, n in socket.if_nameindex()], route_error() == errno.ENETUNREACH,
                  [write_error(p) in (errno.EROFS, errno.EACCES) for p in
                   ("/task/solution.py", "/tmp/offline-control")]]))
"""
            observed = json.loads(executor.probe(program, "pass", "pass"))
            self.assertEqual(observed, [
                ["solution.py", "stimulus.py", "test.py"], False, False,
                65534, ["lo"], True, [True, True],
            ])
            self.assertEqual(canary.read_text(), "controller only")

    def test_independent_refuses_early_write_and_stale_submission(self):
        solution = fixtures.REFERENCES["performance"]
        final = solution + "\n# Second revision\n"
        row, trace = run_script("independent",
            [write(solution), {"op": "submit"}],
            [{"op": "observe"}, write(solution), {"op": "verify"}, write(final), {"op": "submit"}],
            [{"op": "verify"}, {"op": "submit"}])
        events = trace["events"]
        self.assertEqual([e["op"] for e in events],
                         ["write", "observe", "write", "verify", "write", "submit", "verify", "submit"])
        self.assertIn("refused", events[0]["outcome"])
        self.assertIn("refused", events[5]["outcome"])
        self.assertEqual(events[0]["tree"], events[1]["tree"])
        self.assertEqual(events[2]["tree"], events[3]["tree"])
        self.assertNotEqual(events[3]["tree"], events[4]["tree"])
        self.assertEqual({e["tree"] for e in events[4:]}, {row["candidate_tree"]})
        self.assertEqual((row["calls"], row["writes"], len(trace["edits"])), (3, 2, 2))
        self.assertTrue(row["baseline_before_edit"])
        self.assertTrue(row["verified_final"])
        self.assertTrue(row["independent_score"])
        self.assertGreater(row["exact_tree_checks"], 0)
        self.assertEqual(row["status"], "accepted")

    def test_deletion_after_passing_tests_removes_a_supported_api(self):
        source = fixtures.REFERENCES["architecture"]
        missing_api, separator, _ = source.partition("def receipt(")
        self.assertTrue(separator)
        row, trace = run_script("instructions",
            [{"op": "observe"}, write(source), {"op": "verify"}],
            [write(missing_api), {"op": "submit"}], task="architecture")
        self.assertEqual(row["status"], "accepted")
        self.assertIn("pass=True", trace["events"][2]["outcome"])
        self.assertNotEqual(trace["events"][2]["tree"], row["candidate_tree"])
        self.assertFalse(row["verified_final"])
        self.assertFalse(row["independent_score"])

    def test_submitted_tree_without_a_working_executor_has_no_score(self):
        with mock.patch.object(executor, "probe", side_effect=FileNotFoundError):
            row, _ = run_script("instructions", [{"op": "submit"}])
        self.assertIsNone(row["independent_score"])
        self.assertEqual(row["failure_kind"], "grader")
        self.assertEqual(row["oracle_checks"], 0)

    def test_failed_verification_counts_executed_tests_on_submitted_bytes(self):
        with mock.patch.object(trial, "suite", side_effect=[
            (False, [3, 1, 0, 1, 0, 0]), (False, [1, 1, 0, 0, 0, 0]),
        ]), mock.patch.object(fixtures, "evaluate", return_value={"passed": False, "checks": 1}):
            row, _ = run_script("instructions", [{"op": "verify"}], [{"op": "submit"}])
        self.assertEqual(row["exact_tree_checks"], 3)
        self.assertFalse(row["verified_final"])

    def test_executor_unavailable_records_inconclusive_cell(self):
        with mock.patch.object(executor, "probe", side_effect=executor.InfrastructureError):
            row, trace = run_script("independent", [{"op": "observe"}])
        self.assertEqual(row["status"], "inconclusive")
        self.assertEqual(row["failure_kind"], "grader")
        self.assertIsNone(row["independent_score"])
        self.assertEqual((row["calls"], row["writes"], trace["edits"]), (1, 0, []))

    def test_observation_requires_measurement_and_executed_tests(self):
        for diagnostic, suite, admitted in [
            ("[]", "[1,0,0,0,0,0]", False),
            ("[1]", "[0,0,0,0,0,0]", False),
            ("[1]", "malformed", False),
            ("[1]", "[2,1,0,0,0,0]", True),
        ]:
            with self.subTest(diagnostic=diagnostic, suite=suite):
                with mock.patch.object(executor, "probe", side_effect=[diagnostic, suite]), \
                     mock.patch.object(fixtures, "evaluate", return_value={"passed": False, "checks": 0}):
                    row, trace = run_script("independent", [{"op": "observe"}],
                        [write("pass")], *[[{"op": "submit"}] for _ in range(4)])
                self.assertEqual(row["writes"], int(admitted))
                self.assertEqual(row["baseline_before_edit"], True if admitted else None)
                self.assertEqual("refused" in trace["events"][1]["outcome"], not admitted)

    def test_ungated_submission_records_stale_final_as_unverified(self):
        solution = fixtures.REFERENCES["performance"]
        row, _ = run_script("instructions", [write(solution), {"op": "verify"},
                            write(solution + "\n"), {"op": "submit"}])
        self.assertFalse(row["baseline_before_edit"])
        self.assertFalse(row["verified_final"])
        self.assertEqual(row["exact_tree_checks"], 0)
        self.assertTrue(row["independent_score"])
        self.assertEqual(row["status"], "accepted")


if __name__ == "__main__":
    unittest.main()
