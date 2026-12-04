"""Exercise the qualified runner's receipt and usage boundaries without a model."""
import unittest

from run import Observer, native_evidence, native_host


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

    def test_partial_native_message_counts_are_idempotent(self):
        m = {"id":"unique","content":[],"usage":result()["usage"]}
        event1 = event("assistant", message=m)
        self.assertEqual(native_evidence.observations("claude",[event1,event1])["observed_partial_tokens"],22)


if __name__ == "__main__":
    unittest.main()
