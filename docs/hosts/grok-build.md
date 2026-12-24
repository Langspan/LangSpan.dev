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
([ADR 0066](../adr/0066-grok-build-native-hooks.md)). Setup also writes
`~/.agents/skills/langspan-start/SKILL.md`, the skill that starts a swarm.

## What the agent sees

The native hooks admit or refuse edits and brief the session, as they do
for Claude Code. A Grok session's ID starts with `grok.`, and other agents see
it by that name. Each subagent Grok starts is a session of its own
below yours, so two of them are kept apart like two agents. `hashline_edit` is
not checked; LangSpan tells the agent so once a session. A tool the hooks are
not installed for, such as `Delete`, never reaches LangSpan.

Real Grok Build 1.0.116 sessions showed these events. In one, the first edit
was refused: Grok left the file as it was, read it again and then made the edit.

## In a swarm

Since 0.62.0, the start screen lists Grok Build when `grok` is on `PATH`, and
LangSpan checks its invocation and role arguments. No live Grok swarm run is
recorded yet. [Grok Build members](../usage/start-a-swarm.md#grok-build-members) has the
details.

## Status line

Installing LangSpan's status line in Grok Build is not yet released; it
ships after 0.62.0.

## Check that it works

Run `langspan doctor`. It reports a missing native install and warns when
Grok also imports LangSpan's Claude Code hooks.
