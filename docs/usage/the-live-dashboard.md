# The live dashboard

This page moved. LangSpan has one terminal interface. Run `langspan` or `langspan live`. The screen is **1 Progress** and **2 Map**. When nothing is set up, that screen asks which tools to connect.

`langspan dashboard` prints a pointer to `langspan` and exits 0. `langspan setup --interactive` prints how to open onboarding and exits 0. Scripts use `langspan status --json` or `langspan watch --ndjson`.

## Watch from a terminal

Open the one TUI with `langspan`. Progress lists what needs you. Map shows the files agents are editing and who is waiting. Press `n` for **New swarm**, type a goal, and set one to four agents before Enter.

## Compatibility pane

`langspan swarm view` opens the older control pane. It is not the one TUI. Overview is `0`, Agents `4`, Lanes `5`, Workspaces `6`, Activity `7`, and Swarm `9`. `p` pauses, `/` filters, and `?` lists keys. Enter inspects the selected row. `:` or Ctrl-P opens the command palette.

## Replay

The browser replay view is retired. `langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan dashboard` prints a pointer to `langspan` and exits 0.
