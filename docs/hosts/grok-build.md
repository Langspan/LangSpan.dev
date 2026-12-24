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
langspan setup
```

`langspan setup` connects Grok Build when it finds its home. It writes
LangSpan's native Grok hooks to `~/.grok/hooks/langspan.json` (or under
`GROK_HOME`), and a `[ui.status_line]` table in Grok's `config.toml` that shows
LangSpan's counts, unless you already have a status line there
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

`langspan swarm start` accepts `grok` as a lead or member. No live Grok swarm
run is recorded. [Grok Build members](../usage/start-a-swarm.md#grok-build-members) has the
details.

## Check that it works

Run `langspan doctor`. It reports a missing native install and warns when
Grok also imports LangSpan's Claude Code hooks.
