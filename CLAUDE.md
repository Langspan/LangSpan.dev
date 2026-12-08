# LangSpan, for Claude

@AGENTS.md

## Claude-specific
- Never rephrase a command to get past a `.claude/settings.json` deny rule or a hook refusal; stop and ask the owner. The deny rules match only the usual spelling of a command.
- Use subagents for broad research or parallel investigation, and keep the main context for decisions. Before starting more than one, read the `multi-agent-scaling` skill.
