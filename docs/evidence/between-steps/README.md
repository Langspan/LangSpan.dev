# A notice between steps reaches an idle Claude Code session: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332
running interactively in a pseudo-terminal, a debug build of `trunk`, hooks
installed with `langspan hooks install claude-code --apply` in a temporary Git
repository with its own coordinator. Sign-in was the agents' own folder. Fixes
#282. Paths are rewritten to `/work/demo`.

Run: `LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_EVIDENCE_DIR=DIR cargo nextest run
--test claude_between_steps --run-ignored only`
([test](../../../tests/live/claude_between_steps.rs),
[driver](../../../tests/live/pty_claude_between.py)). Three runs passed (the first two
before the test bounded the quiet period by a `done` file); the notice-text
check was then tightened to match the retained output; this folder keeps the third.

## What ran

1. The session read `src/main.rs`, which calls `upload` from `src/upload.rs`,
   then ran `sh wait.sh` (`touch started; sleep 100; touch done`) with the Bash tool. The
   run named that one command in `--allowedTools` with
   `--permission-mode default`; no prompt was approved automatically.
2. The test waited for `started`, then 35 s more (monotonic clock). The
   session made no hook call in that time.
3. A second LangSpan session, driven through the real hook binary (not a
   second Claude Code), rewrote `upload` to take a `retries` argument.

The sender is a hook-driven session, as in `tests/between_steps.rs`; the
receiving host, its hooks, the watcher and the wake are real.

## Observed

- [langspan-events.json](langspan-events.json): `interface_changed` (seq 20),
  then one `interface_notices_told` to the Claude Code session with `via`
  `between_steps` (21) and its `context_added` (22), all before the Bash
  call's own post-tool event (24). The coordinator told it while the command
  ran.
- [session-output.txt](session-output.txt): the agent quoted the notice (the
  terminal render drops some spaces): `Interface change in "src/upload.rs"
  ... function "upload" changed from "pub fn upload(path: &str) -> bool" to
  "pub fn upload(path: &str, retries: u32) -> bool"`, naming `src/main.rs`,
  and said the one-argument call would not compile. It changed nothing. The
  agent wrote that the reminder arrived after the command finished, so
  Claude Code may hold a reminder until the running tool returns; the log
  shows only when LangSpan told it.

## What this does and doesn't show

It shows receipt and a quoted notice in an interactive session after more than
30 s without a hook call, which is the issue's ask. It is one run with one
model. It does not measure repair or relay
([mission](../../mission.md#what-success-means)).

Headless: the watcher exits 0 at once under `claude -p`, so a notice never
ends or blocks a headless turn; `tests/live/claude_headless.rs` (#534) covers
that on the host, and a headless session still gets notices in its next
briefing.
