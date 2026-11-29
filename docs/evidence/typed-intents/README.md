# A declared rename reaches a real Claude Code session: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`; the first session resumed with `--resume`), a debug
build of `trunk`, hooks installed with `langspan hooks install claude-code
--apply` in a temporary Git repository with its own coordinator. Sign-in was
the agents' own folder (`CLAUDE_CONFIG_DIR`), `--permission-mode default`. The
readers had no allowed-tools list, and the renaming session's list named the
one `langspan` command it ran and `sleep 90`, so no prompt was approved by any
mechanism. Issue #33. Paths are rewritten to `/work/demo`.

Run: `LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_EVIDENCE_DIR=DIR cargo nextest run
--test claude_typed_intents --run-ignored only`
([test](../../../tests/live/claude_typed_intents.rs)). Two earlier runs
passed, one with a hook-driven second session and one that failed before the
test required the Read tool and a live second session; this folder keeps the
run that passed with two real sessions.

## What ran

1. The repository has `src/net.rs` (defines `upload`) and `src/cli.rs` (calls
   it). A session that does no work started the index, which scanned both.
2. Session B, a real Claude Code session, used its Read tool on `src/cli.rs`
   and said which name it calls (the control: no plan existed): `upload`.
3. Session A, a second real Claude Code session, ran
   `langspan intent set claude-code.00000033-… src/net.rs --kind rename
   --symbol upload --to put_file` with its Bash tool, then a 90 s `sleep` so it
   stayed a running peer.
4. Session B was resumed with the same question, asked to quote any LangSpan
   reminder about a rename.

## Observed

- [session-output.txt](session-output.txt): before the plan B answered
  `upload`. After it, with no tool call, B answered `put_file` and quoted the
  briefing line: `plans to rename "upload" to "put_file"; your recent file
  "src/cli.rs" mentions it;`.
- [langspan-events.json](langspan-events.json): the `intent_set` event carries
  the typed part (`kind` `rename`, `symbol` `upload`, `to` `put_file`).
- A run before the Read requirement had B read the file with `cat` in the
  Bash tool; B was then told only that the other session had declared an
  intent, with no prediction line, because a file a shell command printed is
  not one B has read. That run is why the prompt asks for the Read tool.

## What this does and doesn't show

It shows that the plan reached the receiving agent's prompt before it chose a
name, and that the agent used it: the issue's outcome, in one run with one
model and a prompt that asked for the reminder. It does not show that the
agent would have noticed without being asked, that it waits or adapts in an
edit, or any reduction in repair or relay
([mission](../../mission.md#what-success-means)). The reverse line, told to
the renamer, and the unavailable-scan line are covered by the daemon test
`tests/typed_intents.rs` and the core tests, not by this run.
