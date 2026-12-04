# Start a swarm

> **Not yet available.** Starting a swarm is planned in
> [ADR 0063](../adr/0063-start-a-crew-from-langspan.md) slice 2 (tracked in
> [issue #1146](https://github.com/Langspan/LangSpan.dev/issues/1146) and
> [the slice 2 plan](../plans/0063-slice-2-swarm-start.md)). Swarms are not
> built or released; this page is a draft of the planned interface.

**For:** developers who want to start several coding agents together on one
task in a shared checkout.
**Covers:** the planned slice 2 swarm launcher for Claude Code in `tmux` panes,
the control pane, the task ledger and stopping a swarm.

A **swarm** is the group of agents you start together on one task. You pick one
**lead** and up to three other agents (4 members at most). LangSpan opens each
agent's interactive **harness** in its own `tmux` pane, registers and briefs
every session before its first turn, and coordinates their edits, messages and
task ledger while the lead plans and delegates the work. Sessions you start by
hand stay coordinated as before.

## Planned requirements (slice 2)

- **Platform:** macOS, Linux or WSL. Native Windows refuses to start a swarm
  ([ADR 0055](../adr/0055-windows.md)).
- **`tmux`:** version 3.2 or later. Setup and `langspan doctor` check for
  `tmux` and print the install command for your platform if it is missing.
- **Harness:** Claude Code only in slice 2, with LangSpan's hooks installed for
  the workspace. Other harnesses (`codex`, `cursor-agent` and `agy`) wait for
  later slices after passing their acceptance evidence.

## Starting a swarm (planned)

In the terminal interface, select the **Start a swarm** row on the home screen
(or press `n` or open the command palette) to pick the lead and other agents.
In slice 2, the start screen shows **How far: until checks pass** and
**Mode: Your settings** as read-only lines; no permission-bypass flag is
passed.

From the command line, run:

```sh
langspan swarm start --lead claude-code --with claude-code
```

One live swarm is allowed per workspace. Starting a second swarm in the same
workspace refuses and names `langspan swarm stop`. Starting a swarm from inside
an existing swarm (`LANGSPAN_SWARM` set) is also refused.

### How `tmux` runs

- **Outside `tmux`:** LangSpan starts a private `tmux` server with `-L` and
  `-f /dev/null`, so it never reads or changes your `~/.tmux.conf` or
  `~/.config/tmux/tmux.conf`.
- **Inside your `tmux`:** LangSpan opens the swarm as one new window in your
  current session without setting global options, key bindings or sourcing
  files.

The control pane appears at the top with the agent panes side by side below it.
Give the lead your task in the lead's pane.

## Registration, the brief and waiting on you (planned)

Before Claude Code's first turn, LangSpan registers each member's session and
gives every member the same fixed brief: who is in the swarm, who leads, the
cap of 4, and how to use `langspan message`, `handoff` and `langspan task`.
Nothing from a repository or another agent enters the brief.

Members share one checkout and build cache and allow about one heavy build
per three cores. They pause new workers if load exceeds the core count or
the coordinator slows. At the end of a task they capture verified lessons
in a check, test, type, issue or guide, with dated evidence, or say why
nothing merits keeping.

Each agent runs under your own Claude Code permission settings. When any pane
waits on you (a permission prompt, a question, a pane that has not joined yet
or an idle prompt), the control pane and the terminal window title flag that
member, and one key moves focus to its pane.

## Task ledger (planned)

Swarm members track work through the coordinator's **task ledger** (up to 64
tasks per swarm):

```sh
langspan task add|claim|block|verify|done|reopen|list --session SESSION
```

A member can claim an open task, mark a claimed task `blocked` (with a reason)
or `verified` (with evidence), or release it back to `open`. Only the lead can
mark a `verified` task `done` or reopen a task.

## Stopping a swarm (planned)

To stop a running swarm and end its agent panes, press the Stop key in the
control pane (with confirmation) or run:

```sh
langspan swarm stop
```

Stop checks the `@langspan-swarm` pane tag and ends only panes that belong to
that swarm. Closing the outer terminal window leaves the private `tmux` server
running until you stop the swarm.

## Related documents

- [ADR 0063: Start a swarm of agents from LangSpan](../adr/0063-start-a-crew-from-langspan.md)
- [Plan: ADR 0063 slice 2](../plans/0063-slice-2-swarm-start.md)
- [Threat model: Starting a swarm](../security/threat-model.md#starting-a-swarm)
- [Roadmap issue #1146](https://github.com/Langspan/LangSpan.dev/issues/1146)
