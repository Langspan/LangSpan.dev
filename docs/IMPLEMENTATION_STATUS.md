# LangSpan implementation status

## Current summary: version 0.70.0 <!-- x-release-please-version -->

The crate in `Cargo.toml` is at 0.70.0. <!-- x-release-please-version -->
What each release changed, and when, is in [CHANGELOG.md](../CHANGELOG.md).

What LangSpan does today is described by the [command reference](reference/cli.md),
the [feature map](feature-map.md) and the [guides](README.md). Tests hold the
first two to the code. What it doesn't cover is in [limits](concepts/limits.md).

## Runs with real agents

The test suite uses real daemons, Git repositories and processes, and replays
recorded hook events. It starts no real agent. The runs below did. Each folder
says which versions ran, what was seen and what wasn't.

| Tool | What was run |
| --- | --- |
| Claude Code | [Hooks and refusals](evidence/m2-claude-code/README.md), [briefings](evidence/m4-briefing/README.md), [stale writes](evidence/m6-stale-source/README.md), [end of a turn and of a tool batch](evidence/turn-events/README.md), [file writes in shell commands](evidence/heredoc-rewrite/README.md), [a commit that would undo a peer's lines](evidence/revert-hold/README.md), [standing decisions](evidence/decision-hold/README.md) |
| Codex | [Hooks, refusals and commits](evidence/codex-real-host/README.md), [end of a turn](evidence/codex-turn-events/README.md), [news in the middle of a turn](evidence/codex-mid-turn/README.md), [as a swarm member](evidence/swarm-host-codex/README.md) |
| Antigravity | [As a swarm member](evidence/swarm-host-agy/README.md) |

Grok Build has no kept run in the repository. Neither has a complete swarm run with
Antigravity or Grok Build. Installing through
[Homebrew](evidence/homebrew/README.md) was run on a real tap.
