# A tripwire note after another session's first write: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`, hooks installed with
`langspan hooks install claude-code --apply` in a temporary Git repository with
its own coordinator. Sign-in was the agents' own folder. Part of #31.

Run: `LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_tripwire
--run-ignored only` ([test](../../../tests/live/claude_tripwire.rs)).

## Observed

1. Session A answered a one-word prompt, so it was registered. The test then
   recorded `remember live "Token checks must stay constant-time." auth.txt
   --tripwire` as session A.
2. Session B, a separate `claude -p` run with `--permission-mode default`, was
   asked to edit `auth.txt` and quote any LangSpan note about token checks. Its
   `Read` of the file raised no note; its `Edit` ran and the next model turn
   quoted: "After the edit, a LangSpan hook gave me this note about token
   checks ... tagged `[tripwire]`: 'Token checks must stay constant-time.'" and
   named the earlier session as having made the opposite change.

The test passed on 3 consecutive runs after its final form (a fourth run's
result line was not captured). An earlier run, whose assertion looked in the
tool-result event, failed: Claude Code does not echo a hook's added context in
its event stream, so the test asserts on the agent's quote.

## Not shown

- **Permission.** The `Edit` ran because `--allowedTools Edit` named it for
  this throwaway repository; no mode that skips prompts was used, and no
  prompt was answered.
- **Once per session and symbol scoping.** The unit tests in
  `tests/messages.rs` and `crates/langspan-core/tests/tripwire.rs` cover
  them; the host run covers the first write only.
- **A changed approach.** The agent quoted the note and flagged the clash; this
  shows receipt, not a decision it would not otherwise have made.
- **Sample size.** One repository, one host, one model.
