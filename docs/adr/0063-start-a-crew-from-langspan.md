# ADR 0063: Start a swarm of agents from LangSpan

**Status:** Superseded, 24 December 2026: `langspan swarm start` was removed
with everything that ran on tmux, the swarm records and the task ledger. The
earlier text is in Git history.

**Decision.** There is one kind of team. The person's own tool starts the
agents, and each one is an ordinary LangSpan session.
[Start a team](../usage/start-a-team.md) says how in each tool. LangSpan starts
no agents and records no membership.

**What is lost.** Agents that keep working after the window is closed, a pane
to watch each agent in, and starting several tools with one command.
Antigravity and Grok Build stay coordinated when a person opens several
windows.
