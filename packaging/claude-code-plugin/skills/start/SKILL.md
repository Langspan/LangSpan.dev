---
name: start
description: Start a team of coding agents (Claude Code, Codex and others) on a goal in this repository with LangSpan, setting up whatever is still missing. Use when the person asks for a swarm, a team of agents, or to set up LangSpan.
argument-hint: GOAL
allowed-tools: Bash(langspan swarm check *), Bash(langspan swarm view *)
---

Start a LangSpan swarm on this goal: $ARGUMENTS

The steps are in the skill that LangSpan's setup writes. Read them and follow them:

```sh
cat "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/langspan-start/SKILL.md"
```

If that file is missing, LangSpan isn't set up here. Tell the person that you can install it now, and that this puts the program in `~/.local/bin`, connects it to every supported coding tool it finds, and adds a login service and a status line. The installer checks that the download is intact; it can't prove who made it. After their yes run this, which Claude Code asks them to approve, then read the file above:

```sh
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh -s -- --yes
```

If the file is still missing, say why from what the installer printed, and offer to try again.
