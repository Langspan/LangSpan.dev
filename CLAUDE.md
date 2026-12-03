# LangSpan, for Claude

@AGENTS.md
@docs/mission.md

## Claude-specific
- `.claude/settings.json` denies force pushes, `--no-verify` and reading secret files. These rules catch the usual way of writing a command, but they are not a security boundary. Never rephrase a command to get past one; ask the owner instead.
- Use subagents for broad research or parallel investigation, and keep the main context for decisions. Before starting more than one, read the `multi-agent-scaling` skill.
- The engineering skills reach Claude Code through the links in `.claude/skills/`, which point to `.agents/skills/`. When an objective matches a row of [the catalog's routing](docs/engineering/catalog.md#routing), invoke that skill with the Skill tool before planning, even if the user didn't name it.
