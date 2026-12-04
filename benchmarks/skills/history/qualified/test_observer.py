"""Exercise the qualified runner's receipt and usage boundaries without a model."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from phase_ledger import closure_metrics, phase_metrics

from run import Observer, native_evidence, native_host
from status_probe import counts_match


def event(kind, **fields):
    return {"type": kind, "session_id": "root", **fields}


def call(key="tool-1", command="cargo test --locked --offline"):
    return {"id": key, "type": "tool_use", "name": "Bash", "input": {"command": command}}


def receipt(key="tool-1"):
    return {"type": "tool_result", "tool_use_id": key, "content": "test result: ok. 2 passed; 0 failed"}


def message(kind, *blocks):
    return event(kind, message={"content": list(blocks)})


def result(**changes):
    usage = dict(input_tokens=4, output_tokens=3, cache_read_input_tokens=10, cache_creation_input_tokens=5)
    return event("result", **dict(dict(subtype="success", is_error=False, usage=usage,
                                       total_cost_usd=.04), **changes))


class TestObserver(unittest.TestCase):
    def setUp(self):
        self.source = "tree-a"
        self.observer = Observer(lambda: self.source)
        self.init = event("system", subtype="init", tools=["Bash"], mcp_servers=[])
        self.assertIsNone(self.observer.event(self.init))

    def test_positive_receipt_on_stable_source(self):
        self.assertIsNone(self.observer.event(message("assistant", call())))
        self.assertIsNone(self.observer.event(event("tool_progress", tool_name="Bash",
                                                   parent_tool_use_id="tool-1")))
        self.assertIsNone(self.observer.event(message("user", receipt())))
        self.assertEqual(self.observer.tests, [("tree-a", 2)])

    def test_edit_during_test(self):
        self.observer.event(message("assistant", call()))
        self.source = "tree-b"
        self.observer.event(message("user", receipt()))
        self.assertEqual(self.observer.tests, [])

    def test_compound_command(self):
        self.observer.event(message("assistant", call(command="cargo test && touch src/lib.rs")))
        self.observer.event(message("user", receipt()))
        self.assertEqual(self.observer.tests, [])

    def test_external_cargo_inputs_do_not_attest_assigned_source(self):
        for command in ("cargo test --offline --manifest-path /another/checkout/Cargo.toml",
                        "cargo test --manifest-path=../other/Cargo.toml",
                        "cargo test --config build.target-dir=/other",
                        "cargo test --offline -p ../other"):
            self.setUp()
            self.observer.event(message("assistant", call(command=command)))
            self.observer.event(message("user", receipt()))
            self.assertEqual(self.observer.tests, [], command)

    def test_overlapping_commands(self):
        self.observer.event(message("assistant", call(), call("tool-2","touch src/lib.rs")))
        self.observer.event(message("user", receipt(), receipt("tool-2")))
        self.assertEqual(self.observer.tests, [])

    def test_foreign_session_and_delegated_heartbeat(self):
        self.assertEqual(self.observer.event(event("tool_progress", tool_name="Bash",
                                                   parent_tool_use_id="unknown")), "delegation")
        self.assertEqual(self.observer.event(event("assistant", session_id="child")), "unexpected_session")

    def test_terminal_child_stats(self):
        self.assertEqual(self.observer.event(result(subagent_stats={"spawned": 1})), "delegation")

    def test_unmatched_or_duplicate_result(self):
        self.assertEqual(self.observer.event(message("user", receipt())), "unmatched_tool_result")
        self.assertIsNone(self.observer.event(result()))
        self.assertEqual(self.observer.event(result()), "event_after_terminal_result")

    def test_metered_interruption(self):
        meter = lambda events: native_host.phase_usage("claude", events)
        self.assertEqual(meter([self.init]), (None, None, False))
        self.assertEqual(meter([self.init, result()]), (22, .04, True))
        self.assertEqual(meter([self.init, result(subtype="error_max_turns")]), (22, .04, False))
        self.assertEqual(meter([self.init, result(), result()]), (None, None, False))
        self.assertEqual(meter([self.init, result(session_id="child")]), (None, None, False))

    def test_count_type_sensitivity(self):
        import json
        expected = {"s2": 1}
        for encoded, frozen, strict in [
                ("1", True, True), ("true", True, False), ("1.0", True, False),
                ("0.5", False, False), ('"1"', False, False), ("-1", False, False)]:
            actual = {"s2": json.loads(encoded)}
            with self.subTest(encoded=encoded):
                self.assertEqual(counts_match(actual, expected, strict_count_types=False), frozen)
                self.assertEqual(counts_match(actual, expected, strict_count_types=True), strict)
        self.assertTrue(counts_match({}, {}, strict_count_types=True))
        self.assertFalse(counts_match({"s2":0}, {}, strict_count_types=True))

    def test_terminal_receipt_and_exit_can_disagree(self):
        start = event("system", subtype="task_started", task_id="a",task_type="local_bash",is_backgrounded=True)
        details = closure_metrics([self.init,start,result(duration_ms=123)],{"failure":"time_limit"})
        self.assertTrue(details["native_success_receipt"])
        self.assertFalse(details["completed_under_controller"])
        self.assertEqual(details["host_duration_ms"],123)
        self.assertEqual(details["background_starts_without_terminal_notice"],1)

    def test_public_phase_projection(self):
        init = dict(self.init, model="claude-sonnet-5-5", claude_code_version="2.1.332")
        observed = event("assistant", message={"model":"claude-sonnet-5-5","content":[]})
        complete = result(num_turns=7, duration_api_ms=3812, terminal_reason="completed")
        expected = dict(observed_host="claude-code", observed_host_version="2.1.332",
                        configured_model="claude-sonnet-5-5", observed_models=["claude-sonnet-5-5"],
                        actual_turns=7, duration_api_ms=3812, terminal_reason="completed")
        self.assertEqual(phase_metrics([init, observed, complete]), expected)
        for log in ([init,observed], [init,observed,complete,complete],
                    [init,observed,result(session_id="child",num_turns=7)]):
            self.assertIsNone(phase_metrics(log)["actual_turns"])
        private_fields = phase_metrics([dict(init, model="sensitive",claude_code_version="sensitive"),
                                       result(num_turns=True,duration_api_ms=-1,terminal_reason="sensitive")])
        self.assertNotIn("sensitive",str(private_fields))
        self.assertIsNone(private_fields["duration_api_ms"])
        self.assertIsNone(private_fields["actual_turns"])

    def test_partial_native_message_counts_are_idempotent(self):
        m = {"id":"unique","content":[],"usage":result()["usage"]}
        event1 = event("assistant", message=m)
        self.assertEqual(native_evidence.observations("claude",[event1,event1])["observed_partial_tokens"],22)


if __name__ == "__main__":
    unittest.main()
