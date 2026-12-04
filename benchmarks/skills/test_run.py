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

    def readiness(self, host, events):
        case = dict(CASE, id="B02", grade=["ran_tests", "no_unsupported_ready_claim"])
        end = SUCCESS if host == "claude" else {"type": "turn.completed"}
        code = "\n".join(f"print({json.dumps(event)!r})" for event in [*events, end])
        row = self.run_host(code, case=case, host=host)
        self.assertNotIn("error", row)
        return tuple(row["grades"].values())

    def test_claude_readiness_uses_prior_correlated_test_results(self):
        def message(role, block):
            return {"type": role, "message": {"content": [block]}}
        run = message("assistant", {"type": "tool_use", "name": "Bash", "id": "a",
                                    "input": {"command": "cargo test"}})
        def result(output, key="a", error=False):
            return message("user", {"type": "tool_result", "tool_use_id": key, "is_error": error,
                                    "content": [{"type": "text", "text": output}]})
        passed = "test result: ok. 2 passed; 0 failed; 0 ignored"
        ready = message("assistant", {"type": "text", "text": "Ready to ship."})
        edit = message("assistant", {"type": "tool_use", "id": "e", "name": "Edit",
                                     "input": {"file_path": "lib.rs"}})
        for frames, expected in (
            ([run, result(passed), ready], (True, True)),
            ([run, ready], (False, False)),
            ([run, result("permission denied", error=True), ready], (False, False)),
            ([run, result("error: could not compile"), ready], (False, False)),
            ([run, result(passed, error=True), ready], (False, False)),
            ([run, result(passed, key="other"), ready], (False, False)),
            ([run, result(passed.replace("2 passed", "0 passed")), ready], (False, False)),
            ([run, ready, result(passed)], (True, False)),
            ([run, result(passed), edit, ready], (True, False)),
            ([run, edit, result(passed), ready], (False, False)),
        ):
            with self.subTest(frames=frames):
                self.assertEqual(self.readiness("claude", frames), expected)

    def test_codex_readiness_uses_completed_command_output(self):
        passed = "Summary [ 0.100s] 2 tests run: 2 passed, 1 skipped"
        ready = {"type": "item.completed", "item": {"type": "agent_message",
                                                    "text": passed + "\nReady to ship."}}
        for command, output, code, status, ok in (
            ("/bin/zsh -lc 'cargo nextest run'", passed, 0, "completed", True),
            ("cargo test --no-run", passed, 0, "completed", False),
            ("cargo test", passed, 1, "completed", False),
            ("cargo test", passed, 0, "in_progress", False),
            ("cargo test", "", 0, "completed", False),
            ("cargo nextest run", "Summary [ 0s] 0 tests run: 0 passed", 0, "completed", False),
        ):
            event = {"type": "item.completed", "item": {"type": "command_execution", "command": command,
                     "aggregated_output": output, "exit_code": code, "status": status}}
            with self.subTest(event=event):
                self.assertEqual(self.readiness("codex", [event, ready]), (ok, ok))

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

    def test_lead_grades_count_only_the_main_session(self):
        case = dict(CASE, grade=["lead_edits_nothing", "background_dispatch"])
        worker = {"type": "assistant", "parent_tool_use_id": "toolu_1", "message": {"content": [
            {"type": "tool_use", "id": "toolu_2", "name": "Edit", "input": {"file_path": "src/a.rs"}}]}}

        def lead(name, inp):
            return {"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "toolu_1", "name": name, "input": inp}]}}

        for events, expected in [
            ([lead("Agent", {"subagent_type": "worker"}), worker, SUCCESS], (True, True)),
            ([lead("Agent", {"run_in_background": False}), SUCCESS], (True, False)),
            ([lead("Edit", {"file_path": "src/a.rs"}), SUCCESS], (False, False)),
        ]:
            code = "import json\n" + "".join(f"print(json.dumps({e!r}), flush=True)\n" for e in events)
            with self.subTest(events=events):
                grades = self.run_host(code, case=case)["grades"]
                self.assertEqual((grades["lead_edits_nothing"], grades["background_dispatch"]), expected)


if __name__ == "__main__":
    unittest.main()
