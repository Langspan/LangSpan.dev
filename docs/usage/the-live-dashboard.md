# Status in the terminal

LangSpan has no screen of its own: your agents' status bars show it, and `langspan` prints it. Scripts use `langspan status --json`.

## Watch from a terminal

Once a tool is connected, run `langspan` in a terminal. The session heard
from most recently comes first.

```text
2 at work
  Claude Code  shop (main)  now     Add a page that shows the newest users.
  Codex        shop (main)  2m ago  Rename fetch_user to load_user
3 open sessions are idle.

Details: langspan status. Every command: langspan --help
Connected: Claude Code, Codex
```

Each line shows the tool, folder, branch when known, time since last contact
and [task line](automatic-peer-briefings.md#the-task-line). LangSpan groups
subagents with their open parent and shows up to 12 lines. It counts the rest.

A session counts as working for 30 minutes after its last step, for up to
2 hours during a reply, or while it holds an open file edit. Ended sessions
never count. If none are working, you see `Nobody is at work.`

Run `langspan status` for session details and open edits. It tells you if
it left anything out to fit the reply.

## Read it from a script

`langspan status --json` includes a `summary` across all workspaces. It groups the local sessions of the current coordinator run into active, waiting for a file that another session holds, settled and snoozed; the first two add up to `total`. `refusals_today` counts the refused writes and held commits since local midnight.

## Replay

`langspan replay --at` reconstructs coordinator state from the command line.

## Check that it worked

`langspan status` lists the sessions and exits 0.
