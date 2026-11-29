# A declared rename reaches a real Claude Code session: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`, then `claude -p --resume` on the same session), a debug
build of `trunk`, hooks installed with `langspan hooks install claude-code
--apply` in a temporary Git repository with its own coordinator. Sign-in was
the agents' own folder (`CLAUDE_CONFIG_DIR`), `--permission-mode default`, no
allowed-tools list, so no prompt was approved by any mechanism. Issue #33.
Paths are rewritten to `/work/demo`.

Run: `LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_EVIDENCE_DIR=DIR cargo nextest run
--test claude_typed_intents --run-ignored only`
([test](../../../tests/live/claude_typed_intents.rs)). One run is kept here;
the first run, before the retained output was added to the test, passed the
same assertions.

## What ran

1. The repository has `src/net.rs` (defines `upload`) and `src/cli.rs` (calls
   it). A hook-driven session, `alice`, started and the index scanned both.
2. The real session read `src/cli.rs` and was asked which name it calls and to
   quote any LangSpan reminder about a rename (the control: no plan existed).
3. `alice` wrote `src/net.rs` through the real hook and declared
   `langspan intent set claude-code.alice-0033 src/net.rs --kind rename
   --symbol upload --to put_file`.
4. The same real session was resumed with the same question.

## Observed

- [session-output.txt](session-output.txt): before the plan the agent read
  `src/cli.rs` and answered `upload`, `LINE: NONE`. After it, with no tool
  call, it answered `put_file` and quoted the briefing line: `plans to rename
  "upload" to "put_file"; your recent file "src/cli.rs" mentions it;`.
- [langspan-events.json](langspan-events.json): the `intent_set` event carries
  the typed part (`kind` `rename`, `symbol` `upload`, `to` `put_file`).

## What this does and doesn't show

It shows that the plan reached the receiving agent's prompt before it chose a
name, and that the agent used it: the issue's outcome, in one run with one
model and a prompt that asked for the reminder. It does not show that the
agent would have noticed without being asked, that it waits or adapts in an
edit, or any reduction in repair or relay
([mission](../../mission.md#what-success-means)). The reverse line, told to
the renamer, and the unavailable-scan line are covered by the daemon test
`tests/typed_intents.rs` and the core tests, not by this run.
