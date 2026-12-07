# LangSpan, for Claude

@AGENTS.md
@docs/mission.md

## Claude-specific
- `.claude/settings.json` denies force pushes, `--no-verify` and secret reads (`tests/claude_plugin.rs` keeps the rules), for the usual spelling of each command only. Never rephrase a command to get past a deny rule or a hook refusal; stop and ask the owner.
- Use subagents for broad research or parallel investigation, and keep the main context for decisions. Before starting more than one, read the `multi-agent-scaling` skill.
- When an objective matches a row of [the catalog's routing](docs/engineering/catalog.md#routing), invoke that skill with the Skill tool before planning, even if the user didn't name it.
