# The live dashboard

LangSpan has no screen of its own: your agents' status bars show it, and `langspan` prints it. Scripts use `langspan status --json`.

## Watch from a terminal

In a terminal, `langspan` prints a short status: how many agents are working, who waits for you, and the tools connected. `langspan status` lists sessions and open edits. `langspan` also names the newest refusals: the agent, the file and who was editing it.

## Read it from a script

`langspan status --json` includes a `summary` across all workspaces. It groups the local sessions of the current coordinator run into active, waiting for a landing turn, needing human input, settled and snoozed; the first three add up to `total`. `refusals_today` counts the refused writes and held commits since local midnight. The summary is null when the coordinator lacks the capability.

## Swarm control pane

`langspan swarm view [SWARM]` prints who works, who waits for you and why, what holds others up (refused edits, files to reread, held commits and waiting landings), and task progress. `--member NAME` shows one member with its session ID. With `--wait` it ends when an agent needs you, so a tool can run it in the background and tell you where you are. While an agent has not joined, it says so instead of saying that no agent is waiting. With `--follow` it stays current; the top pane of a swarm's window runs it. The window title names the waiting agent, and `langspan swarm attach` goes to it, or to the member you name with `--member`. `langspan swarm message TEXT [--to NAME]` writes to every member or one.

`langspan swarm end` ends the run for review and `langspan swarm stop` closes its panes.

## Replay

`langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan` prints one line for the agents working and exits 0.
