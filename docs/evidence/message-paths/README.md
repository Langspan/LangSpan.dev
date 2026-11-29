# A message to a file reaches the Claude Code session that read it: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code headless
(`claude -p`, then `--resume`), a debug build of `trunk`, hooks installed with
`langspan hooks install claude-code --apply` in a temporary Git repository
with its own coordinator. Sign-in was the agents' own folder. Part of #63.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_EVIDENCE_DIR=DIR
cargo nextest run --test claude_message_paths --run-ignored only`
([test](../../../tests/live/claude_message_paths.rs)). One run, which passed.
`--permission-mode default`, no allowed-tools list (Read needs no approval);
nothing was approved by any mechanism.

## What ran

1. A second session, `claude-code.bob-0063`, was started through the real
   hook binary (not a second Claude Code).
2. The real session read `src/api.rs` with the Read tool.
3. `langspan message live ... --to-path src/api.rs --from claude-code.bob-0063`
   and the same to `src/db.rs`, a file the real session never touched.
4. The real session was resumed and asked to quote the messages shown to it.

## Observed

- [session-output.txt](session-output.txt): the send to `src/api.rs` lists the
  real session in `now_concerned`; the send to `src/db.rs` lists none. The
  agent quoted only the `src/api.rs` message
  (`UploadResponse.id is now upload_id.`) and not the other.
- [langspan-events.json](langspan-events.json): both `message_sent` events and
  the acknowledgement by the real session.

## What this does and doesn't show

It shows receipt by the session that had read the file, and none by one that
had not, on Claude Code. It is one run with one model. Codex was not run: the
owner limited this work to Claude Code, so the issue's Codex real-host run
remains. A symbol message (`--to-symbol`) was not run on a real host, and
receipt is not a changed edit
([mission](../../mission.md#what-success-means)).
