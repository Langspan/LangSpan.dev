# Status in the terminal

LangSpan has no screen of its own: your agents' status bars show it, and `langspan` prints it. Scripts use `langspan status --json`.

## Watch from a terminal

`langspan status` lists sessions and open edits. In a terminal, `langspan` alone prints the same below the tools that are connected.

## Read it from a script

`langspan status --json` includes a `summary` across all workspaces. It groups the local sessions of the current coordinator run into active, waiting for a landing turn, needing human input, settled and snoozed; the first three add up to `total`. `refusals_today` counts the refused writes and held commits since local midnight.

## Replay

`langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan status` lists the sessions and exits 0.
