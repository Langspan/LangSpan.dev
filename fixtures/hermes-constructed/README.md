# Constructed Hermes agent events

These events were **constructed, not captured**. Their shape follows the
shell-hook payload builder `_payload_fields` in `agent/shell_hooks.py` and
the keyword arguments each event is fired with (`model_tools.py`,
`agent/turn_context.py`), at tag `v0.23.5` of `NousResearch/hermes-agent`,
read on 28 November 2026 ([ADR 0053](../../docs/adr/0053-hermes-agent-adapter.md)).
`/work/demo` stands for the repository root; the tests replace it.

A capture from a real run, taken with `LANGSPAN_CAPTURE_DIR` set for the
hook, goes into `fixtures/hermes-<version>/` and replaces these.
