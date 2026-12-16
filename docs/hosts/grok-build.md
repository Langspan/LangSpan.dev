# LangSpan with Grok Build

**For:** developers who run Grok Build and want its sessions coordinated
with other agents in the same repository.
**Covers:** installing LangSpan for Grok Build, what a Grok session gets and
where the details live.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and start `grok` once, so that its home
exists.

## Install

Run:

```sh
langspan install --hosts claude-code --apply
```

When the Grok home exists, this writes LangSpan's native Grok hooks to
`~/.grok/hooks/langspan.json` (or under `GROK_HOME`). Each hook carries
`--caller grok`. LangSpan never writes `~/.grok/config.toml`
([ADR 0066](../adr/0066-grok-build-native-hooks.md)).

## What the agent sees

The native hooks admit or refuse edits and brief the session, as they do
for Claude Code. The coordinator records Grok sessions as Claude Code
sessions (issue #1201).

## In a swarm

The start screen lists Grok Build when `grok` is on `PATH`. A Grok session
can be a lead or a member (not yet released).
[Grok Build members](../usage/start-a-swarm.md#grok-build-members) has the
details.

## Check that it works

Run `langspan doctor`. It reports a missing native install and warns when
Grok also imports LangSpan's Claude Code hooks.
