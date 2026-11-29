# LangSpan documentation

**For:** everyone who uses LangSpan. Start with the quickstart, then pick the
section that matches what you're doing.
**Covers:** a map of the user documentation. Internal pages for contributors are
listed at the end.

## Start here

- [Quickstart](quickstart.md): install, connect your agents and see a refusal in
  about five minutes.
- [Install and verify](install.md): the install script, npm, the Claude Code
  plugin, a manual install and build from source.

## How-to guides

Task-based pages. Each one starts from a goal.

| Goal | Guide |
| --- | --- |
| Connect Claude Code, Codex, Cursor or Antigravity | [Connect a native agent](usage/connect-a-native-agent.md) |
| Set up everything in one command | [Set up in one command](usage/set-up-in-one-command.md) |
| Try the loop from the command line | [Try the coordination loop with the CLI](usage/try-the-coordination-loop-with-the-cli.md) |
| Commit only one session's lines | [Commits in a shared checkout](usage/commits-in-a-shared-checkout.md) |
| Land commits and open one pull request | [Checks and landing](usage/checks-and-landing.md) |
| Make a hold wait instead of refuse | [Coordination policies](usage/coordination-policies.md) |
| Tell another session something | [Recap, notes and messages](usage/recap-notes-and-messages.md) |
| Share work metadata with teammates | [Share context through a Git remote](usage/share-context-through-a-git-remote.md) |
| Watch sessions live | [The live dashboard](usage/the-live-dashboard.md) |
| Find where a name is defined and what uses it | [Look up symbols and affected files](usage/look-up-symbols-and-affected-files.md) |
| Recover from a failed command | [Retries and recovery](usage/retries-and-recovery.md) |
| Move or remove a workspace | [Move, switch and remove a workspace](usage/move-switch-and-remove-a-workspace.md) |

## Reference

- [Usage guide](usage.md): the index of every command page, with the anchors
  earlier versions used.
- [MCP tools](usage/mcp.md): every tool the MCP server offers.
- [Configuration and limits](usage/configuration-and-limits.md)
- [Product reference](reference-overview.md): what agents see, and the evidence
  behind each feature.
- [Coordination protocol](protocol/README.md): the wire format another
  coordinator or client implements.
- [Changelog](../CHANGELOG.md): what changed in each release.

## Concepts

- [How LangSpan works](concepts/how-langspan-works.md): the parts, and what
  happens when an agent writes.
- [The shared checkout](concepts/shared-checkout.md): many agents in one working
  tree, and commits of your own lines.
- [Land and promote](concepts/land-and-promote.md): how commits reach the default
  branch, and what stops the line.
- [Message delivery](concepts/message-delivery.md): how a note reaches a session.
- [Limits and what isn't verified](concepts/limits.md)
- [Security model](security/threat-model.md)
- [Architecture and decisions](architecture.md) and the
  [decision records](adr/0001-local-coordination.md)

## For contributors

[Engineering practice](engineering.md), [development process](development-process.md),
[writing style](writing-style.md), [implementation status](IMPLEMENTATION_STATUS.md)
and the [roadmap](roadmap.md).
