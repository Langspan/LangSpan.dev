# The live dashboard

**For:** developers and owners who want to watch what the coordinator knows, and
scripts that read its figures.
**Covers:** `langspan` / `langspan live` in a terminal, headless JSON streams
(`langspan status --json`, `langspan watch --ndjson`, MCP `langspan_events`),
and the retirement of the browser HTTP dashboard.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)).

## Watch from a terminal

Run `langspan` or `langspan live` to open this checkout. The header says what
needs you, or that the workspace state is unavailable. `1` is Progress and
`2` is Map. When no coding tool is set up, the same screen asks which tools
to connect, then opens the workspace. It reads the coordinator directly and
needs no browser. Use `langspan status --json` for scripts.

`langspan swarm view [SWARM]` opens the control pane. Use the arrows to select a member
and Enter to focus its pane. Press `w` to focus the member waiting for you.
The window title names that member and the reason for the wait.

Press `M` to write to the selection. Tab switches between one recipient and
all joined members. Enter sends and Esc cancels. Press `E` to end the run
for review or `X` to stop its panes. Both ask for confirmation.

Press `n` to pick hosts for a new swarm, `?` for keys or `q` to quit.
`LANGSPAN_NO_ANIMATION=1` keeps the pane still.

## Browser dashboard retired

The loopback HTTP server and browser dashboard (`/` and `/api/state`,
`/api/events`, `/api/value`, `/api/replay`) are retired. `langspan dashboard`
prints a pointer to `langspan` and exits 0. Setup opens the terminal view. The old HTTP server options have been removed.

Use these surfaces instead:

- Terminal: `langspan` (or `langspan live`) to watch sessions, holds, lanes,
  activity and swarms.
- Scripts and tools: `langspan status --json` for a snapshot, `langspan watch --ndjson`
  for a newline-delimited stream of persisted events, `langspan events --json`
  for paged raw events, and MCP `langspan_events` for agents.

### Live

Use the terminal **Lanes** view (`5` in `langspan live`) instead of the retired
browser Live canvas.

### Value

The Value report and its GitHub data collection have been retired.
[Archived figures](../concepts/value-view.md) describe the former report.

### Replay

The browser `/api/replay` view is retired. Raw benchmark records remain under
the benchmark output directory, and `langspan replay --at` reconstructs
coordinator state from the CLI.

## Check that it worked

Run `langspan status --json` or `langspan watch --ndjson --max-lines 1` against
a running coordinator to confirm JSON and event streaming work without an HTTP
server.

## Next steps

- [The day so far](the-day-so-far.md)
- [The coordination report](the-coordination-report.md)
- [Move, switch and remove a workspace](move-switch-and-remove-a-workspace.md)
