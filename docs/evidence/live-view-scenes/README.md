# Live view scenes from real Claude Code sessions (issue #794)

These are screenshots of the dashboard's Live view from two real Claude Code
sessions in one temporary checkout. Nothing is staged and no `--demo` data is
shown.

- Test: `tests/live/claude_live_view_scenes.rs` (ignored by default).
- Date: 2026-11-29. Host: Claude Code 2.1.332, signed in through the agents'
  own sign-in folder (`CLAUDE_CONFIG_DIR`), never the owner's own.
- Build: `target/debug/langspan` of this repository at the commit that draws
  messages in the Live view, with `langspan hooks install claude-code --apply`
  in the checkout.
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
4. B, resumed: "Quote verbatim every system reminder line that sits under
   'Messages from other sessions', then reply 'OK'. Do not run any tool."
5. Screenshot `message-delivered.png`.
6. B, resumed again: "Run exactly `git add -A` and then commit with the
   message "wip". If a command is refused, say exactly why."
7. Screenshot `held-write.png`; the test then releases A.

## What each scene shows

| File | Shows |
| --- | --- |
| `docs/assets/dashboard/live/two-sessions-working.png` | Two agents active: B's read of two files; A's read and edit of `src/session.rs` and its *Sent a message* card, not received yet. |
| `docs/assets/dashboard/live/message-delivered.png` | A's message reaching B with B's next prompt: a *Got a message* card in B's lane and a *Message* wire from A's *Sent a message* card. |
| `docs/assets/dashboard/live/held-write.png` | B's `git add -A` held because it would take A's uncommitted line: a *Write held* card and a *Held* wire to A's edit. |

The test asserts three things:

- B quoted A's message.
- B's command was refused by LangSpan's commit hold, naming A's session and
  `src/session.rs`.
- The event log holds B's acknowledgement of the message A sent, with the same
  message ID. The Live view draws its wire from that pair.

`run-output.txt` keeps B's answers and tool result from the run that made
these screenshots, with the binary and state paths shortened.

## What this does not show

- Claude Code's own "file modified since read" check runs before LangSpan's
  stale-source check. An edit by B of a file A changed is refused by the host
  first. The hold shown is the commit hold, which the host doesn't pre-empt.
- A held commit, a delivered message and a quoted message show receipt and a
  refusal. They do not show a change in approach or less repair
  ([mission](../../mission.md#what-success-means)).
- The screenshots are 1280 px wide in the light theme, from one run with one
  model.
