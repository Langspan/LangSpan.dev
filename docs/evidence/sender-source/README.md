# A message from the agent's shell names its session: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`, hooks installed with
`langspan hooks install claude-code --apply` in a temporary Git repository with
its own coordinator. Sign-in was the agents' own folder. Part of #64.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_sender --run-ignored only`
([test](../../../tests/live/claude_sender.rs)). It passed on one run (19 s).

## Observed

1. The agent's `Bash` tool ran `langspan message live 'taking a.txt' --json`
   with no `--from`. The command's output, as the host returned it, named the
   agent's own session as `from` and carried `sender_source: "shell_hook"`.
2. A second turn ran the same command with `--from claude-code.someone-else`.
   The command failed with `sender_differs` and no message with that request
   id was sent.

## Not shown

- **Codex and Cursor.** Only Claude Code was run on a real host (the owner
  limits real-host runs to Claude Code). Constructed Codex and Cursor shell
  events, through the real hook and a real daemon, are in
  `tests/sender.rs`. Gemini CLI support is removed (ADR 0033), so it has no
  case.
- **Permission.** `--allowedTools` named only the one `langspan` binary for
  this throwaway repository; no mode that skips prompts was used.
- **The reader's line.** That the reader's briefing reads the sender is
  covered by `tests/sender.rs`; this run covers the sender only.
- **Sample size.** One run, one repository, one host, one model.
