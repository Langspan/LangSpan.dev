# Start a team

**For:** a developer who wants several agents on one goal.
**Before you start:** run `langspan setup` and answer yes.

Tell the tool you are in what you want, for example: "Start a team on this:
fix the failing parser test and run the parser suite." The `langspan-start`
skill tells it how. In Claude Code you can also type `/langspan-start GOAL`.

Your conversation leads. It splits the goal and starts the agents with the
tool's own subagents. Each one is an ordinary LangSpan session: it hears what
the others change, and commits its own work. A subagent that changes something gets
[a folder of its own](checks-and-landing.md#landing-by-itself) at its first
write. `langspan status` lists them all.

| Tool | How the team starts |
| --- | --- |
| Claude Code | Subagents in the background. You keep talking to the lead. |
| Codex | Codex's own subagents. The lead waits for them. |
| Antigravity | Antigravity's own subagents. In its unattended mode, work that needs your approval is canceled. |
| Grok Build | Open one window for each agent in your project and give each its part. |

To mix tools, open a second tool in the same project.

The agents end with the conversation that started them. Their edits stay on
disk, and a resumed conversation can go on with them.
