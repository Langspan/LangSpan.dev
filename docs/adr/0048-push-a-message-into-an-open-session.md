# ADR 0048: Push a message into an open session

**Status:** Removed on 24 December 2026. Accepted 29 November 2026 for
[issue #21](https://github.com/Langspan/LangSpan.dev/issues/21) (roadmap A16).

## What it was

A message sent with `--now` went into the recipient's running Claude Code
session at once, through its `langspan mcp` process and Claude Code's channel
(`claude/channel`), instead of at the next hook. It was off by default; the
recipient turned it on with `langspan install --accept-push on`.

## Why it went

A feature is on by default or it goes, and this one could not be on:

- Claude Code 2.1.332 shows such a message only when started with
  `--dangerously-load-development-channels server:langspan`, which asks the
  person to confirm a warning and which `claude -p` ignores.
- Started any other way, Claude Code drops the message without an error, while
  LangSpan recorded it as delivered. On by default, it would lose messages.
- Codex, Grok Build and Antigravity have no such way in.

## What holds now

A message stays pending until one of the recipient's hooks places it, so
nothing is lost. The case given up is a Claude Code session that is idle or
thinking: it hears the message at its next hook
([when a message arrives](../concepts/message-delivery.md#when-a-message-arrives)).

Look again when a host shows such a message without a special start and says
whether it did.
