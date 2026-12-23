# The live dashboard

This page moved. LangSpan has no screen of its own: the browser dashboard and the full-screen terminal view are retired, and your agents' status bars show LangSpan. `langspan live` and `langspan dashboard` say so and exit 0. Scripts use `langspan status --json` or `langspan watch --ndjson`.

## Watch from a terminal

In a terminal, `langspan` prints a short status: how many agents are working, who waits for you, and the tools connected. `langspan status` lists sessions and open edits. `langspan watch` prints what happens as it happens. `langspan` also names the newest refusals: the agent, the file and who was editing it.

## Swarm control pane

`langspan swarm view [SWARM]` prints who works, who waits for you and why, what holds others up (refused edits, files to reread, held commits and waiting landings), and task progress. `--member NAME` shows one member with its session ID. With `--follow` it stays current; the top pane of a swarm's window runs it. The window title names the waiting agent, and `langspan swarm attach` goes to it, or to the member you name with `--member`. `langspan swarm message TEXT [--to NAME]` writes to every member or one.

`langspan swarm end` ends the run for review and `langspan swarm stop` closes its panes.

## Replay

The browser replay view is retired. `langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan dashboard` prints a pointer to `langspan` and exits 0.
