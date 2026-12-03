"""Host-process fixtures for the skill evaluation runner. No model calls."""
import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


runner = load("run")
summary = load("summary")
CASE = {"id": "B01", "kind": "behavior", "prompt": "fixture", "grade": ["no_agent_spawn"]}
TEXT = {"type": "assistant", "message": {"content": [{"type": "text", "text": "A handoff."}]}}
SUCCESS = {"type": "result", "subtype": "success", "is_error": False}


class HostLifecycle(unittest.TestCase):
    def run_host(self, code, *, host="claude", timeout=3, case=CASE):
        with tempfile.TemporaryDirectory() as parent:
            checkout = Path(parent) / "repo"
            checkout.mkdir()
            with patch.object(runner, "checkout", return_value=checkout), patch.object(
                runner, "command", return_value=[sys.executable, "-u", "-c", code]
            ):
                result = runner.run_case(case, host, "test", "fixture", 2, timeout, {"wanted"})
            self.assertFalse(checkout.exists())
            return result

    def test_deadline_bounds_silent_child_and_partial_frame(self):
        for output in ("", "partial"):
            with self.subTest(output=output):
                t = time.monotonic()
                result = self.run_host(f"import time; print({output!r}, end=''); time.sleep(20)",
                                       timeout=0.25)
                self.assertFalse(result["pass"])
                self.assertIn("time limit", result["error"])
                self.assertLess(time.monotonic() - t, 3)

    def test_large_stderr_and_completed_result(self):
        r = self.run_host(f"import sys; sys.stderr.write('z' * 2000000); "
                          f"print({json.dumps(TEXT)!r}); print({json.dumps(SUCCESS)!r})")
        self.assertTrue(r["pass"])
        self.assertEqual(r["exit_code"], 0)

    def test_process_failure_and_incomplete_stream_after_output(self):
        for end, expected in (("raise SystemExit(7)", "status 7"), ("pass", "without a completed")):
            with self.subTest(end=end):
                r = self.run_host(f"print({json.dumps(TEXT)!r}); {end}")
                self.assertFalse(r["pass"])
                self.assertIn(expected, r["error"])

    def test_native_error_prevents_a_pass(self):
        for host, event in (("claude", {"type":"result","subtype":"error_max_turns","is_error":True}),
                            ("codex", {"type":"turn.failed"})):
            with self.subTest(host=host):
                r = self.run_host(f"print({json.dumps(TEXT)!r}); print({json.dumps(event)!r})", host=host)
                self.assertFalse(r["pass"])
                self.assertIn("error", r)

    def test_intentional_trigger_stop(self):
        event = {"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Skill","input":{"skill":"wanted"}}]}}
        r = self.run_host(f"import time; print({json.dumps(event)!r}); time.sleep(20)",
                          case={"id":"T01","kind":"trigger","prompt":"fixture","expect":["wanted"]})
        self.assertTrue(r["pass"])
        self.assertTrue(r["stopped_early"])

    def test_summary_counts_incomplete_behavior_in_denominator(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "rows"
            p.write_text(json.dumps({"case":"B01","kind":"behavior","pass":False,"loaded":[],
                                     "error":"fixture timeout"}) + "\n")
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(summary.main([p,p]), 0)
            self.assertIn("errors before/after: 1/1", output.getvalue())
            self.assertIn("behavior without skill_loaded: before 0/1, after 0/1", output.getvalue())


if __name__ == "__main__":
    unittest.main()
