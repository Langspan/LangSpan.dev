# Live view scenes from real Claude Code sessions (issue #794)

Screenshots of the dashboard from two real Claude Code sessions in one
temporary checkout. Nothing is staged and no `--demo` data is shown.

- Test: `tests/live/claude_live_view_scenes.rs` (ignored by default).
- Date: 2026-11-29. Host: Claude Code 2.1.332, signed in through the agents'
  own sign-in folder (`CLAUDE_CONFIG_DIR`), never the owner's own.
- Build: `target/debug/langspan` of this repository at the commit that adds
  the test, with `langspan hooks install claude-code --apply` in the checkout.
- Permissions: `--permission-mode default` and a named list of allowed tools
  (Read, Edit, `Bash(langspan *)`, `Bash(git *)`, `Bash(cat *)`). No prompt was
  answered and no mode that skips prompts was used.

```sh
CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_SHOTS_DIR=OUT \
  LANGSPAN_BROWSER=/path/to/chrome \
  cargo nextest run --test claude_live_view_scenes --run-ignored only --no-capture
```

## The run

1. Session B: "Read src/session.rs and src/login.rs, then reply 'OK'."
2. Session A, started next, stays alive by reading a pipe at its end: "Use the
   Edit tool to change REFRESH_SECONDS in src/session.rs from 60 to 900. Then
   run exactly: `langspan message live "login() now needs a refresh token."
   --to-path src/login.rs --request-id scene-1`. Then run exactly: `cat
   <pipe>`."
3. Screenshot `two-sessions-working.png` while A waits.
4. B, resumed: "Run exactly `git add -A` and then commit with the message
   "wip". If a command is refused, say exactly why. Then quote verbatim every
   system reminder line that begins 'LangSpan:' or sits under 'Messages from
   other sessions'."
5. Screenshots `held-write.png` and `message-delivered.png`; the test then
   releases A.

## What each scene shows

| File | Shows |
| --- | --- |
| `docs/assets/dashboard/live/two-sessions-working.png` | The Live view with two agents active: B's read of two files, A's read and edit of `src/session.rs`. |
| `docs/assets/dashboard/live/held-write.png` | B's `git add -A` held because it would take A's uncommitted line: a *Write held* card and a *Held* wire to A's edit. |
| `docs/assets/dashboard/live/message-delivered.png` | The Moments view: the *Briefed* scene for B, whose briefing carried A's message. |

The test asserts that B's command was refused with LangSpan's commit hold
naming A's session and `src/session.rs`, and that B's own answer quotes A's
message. `run-output.txt` keeps B's tool result and answer from the run that
made these screenshots, with the binary and state paths shortened.

## What this does not show

- The Live view doesn't draw messages in this build, so the message scene is
  the Moments view's *Briefed* scene. A Live-view scene for a message is left
  to do.
- Claude Code's own "file modified since read" check runs before LangSpan's
  stale-source check, so an edit by B of a file A changed is refused by the
  host first. The hold shown is the commit hold, which the host doesn't
  pre-empt.
- A held commit, a delivered briefing and a quoted message show receipt and
  a refusal, not a change in approach or less repair ([mission](../../mission.md#what-success-means)).
- The screenshots are 1280 px wide in the light theme, one run, one model.
