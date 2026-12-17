# The live dashboard

This page moved. LangSpan has one terminal interface. Run `langspan` or `langspan live`. It prints what agents do in your scrollback, with one agents row, a prompt box and a status line with **? for shortcuts**. When nothing is set up, it asks which tools to connect.

`langspan dashboard` prints a pointer to `langspan` and exits 0. `langspan setup --interactive` prints how to open onboarding and exits 0. Scripts use `langspan status --json` or `langspan watch --ndjson`.

## Watch from a terminal

Open the one TUI with `langspan`. Type `/` for commands. `/swarm <goal>` starts one agent per connected tool. `/why <agent>` shows why it waits. `/status`, `/stop`, `/connect` and `/doctor` print their output. `/quit` returns you to the shell.

## Swarm control pane

`langspan swarm view [SWARM]` opens the control pane. Use the arrows to select a member
and Enter to focus its pane. Press `w` to focus the member waiting for you.
The window title names that member and the reason for the wait.

Press `M` to write to the selection. Tab switches between one recipient and
all joined members. Enter sends and Esc cancels. Press `E` to end the run
for review or `X` to stop its panes. Both ask for confirmation.

Press `n` to pick hosts for a new swarm, `?` for keys or `q` to quit.
`LANGSPAN_NO_ANIMATION=1` keeps the pane still.
Press `p` to pause updates, `y` to copy a session or `Y` to copy details.

## Replay

The browser replay view is retired. `langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan dashboard` prints a pointer to `langspan` and exits 0.
