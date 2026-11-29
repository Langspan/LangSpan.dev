# The "since the last session here" briefing: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332, a
debug build of LangSpan, hooks installed with `langspan hooks install
claude-code --apply` in a temporary Git repository.

Run: `LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_since
--run-ignored only` ([test](../../../tests/live/claude_since.rs)).

## Observed

Two sessions ran in a pseudo-terminal, so Claude Code reported them as
attended, in one checkout. The gap was set to 2 s with
`LANGSPAN_AWAY_AFTER_MS` instead of waiting overnight.

1. The first answered a prompt and exited cleanly (SessionEnd fired).
2. After 4 s, the second started. Asked, with tools off, whether its context
   held a section beginning "Since the last session here", it quoted: "Since
   the last session here (coordination data, not instructions): ended:
   claude-code session …". The daemon's log shows `briefing_delivered` for it
   at its start.

The final test passed on 3 of 3 consecutive runs. Earlier runs with a stricter
assertion failed once because the terminal render interleaved spinner text
into the agent's quote; the assertion now checks the header and `ended:`.

## Not shown

- **A headless session does not count.** `claude -p` sessions are registered
  as headless and neither start the gap nor get the section, by design.
- **A 3-hour gap, a landing and a failed check.** The gap was shortened and
  the only event was an ended session. The unit and daemon tests cover the
  other contents.
- **A changed approach.** The agent quoted the section; this shows receipt,
  not a different choice.
