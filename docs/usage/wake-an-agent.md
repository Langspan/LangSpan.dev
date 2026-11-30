# Wake an agent for a message nobody took

**For:** owners who leave a message for a session that has ended, when nobody
starts a session in that repository for hours.
**Covers:** turning wake on, when the coordinator starts Claude Code headless
to take the message up, what that run may do, what it leaves and how it
fails ([ADR 0049](../adr/0049-wake-an-agent-for-an-untaken-message.md)).
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)), Claude Code on your
`PATH`, and owner grants turned on (below).

## Turn wake on

Wake is off for every workspace until you turn it on. It is an owner grant
([configuration and limits](configuration-and-limits.md#commands-that-need-the-owners-own-action)),
so `config.json` needs `"owner_grants": true`, and no MCP tool can turn it on,
change it or start a wake.

```sh
langspan wake enable demo --host claude-code --request-id w-1
langspan message demo "Finish the retry test in tests/retry.rs." tests/retry.rs --request-id m-1
```

`wake enable` finds `claude` on your `PATH` and records its absolute path.
Options, each with its default:

| Option | Default | Range | What it bounds |
| --- | --- | --- | --- |
| `--after-s` | 600 | 60 to 86,400 | How long an owner message waits unacknowledged first |
| `--max-per-day` | 4 | 1 to 24 | Wakes started in the workspace in 24 hours |
| `--run-limit-s` | 1,800 | 60 to 14,400 | A wake's time budget; then `SIGTERM`, and `SIGKILL` 10 s later |

`langspan wake disable demo --request-id w-2` turns it off.

## When a wake starts

```mermaid
flowchart LR
    Msg["Your message<br/>(sent without --from)"] -->|"unacknowledged for --after-s"| Coord["Coordinator,<br/>every 15 seconds"]
    Coord -->|"all conditions hold"| Tree["Worktree and branch<br/>langspan/wake/WAKE"]
    Tree -->|"claude -p PROMPT"| Woken["Woken session"]
    Woken -->|"start briefing acknowledges it"| Done["No second wake"]
    Coord -->|"any condition fails"| Wait["Message waits<br/>for a session"]
```

*Figure 1. The coordinator checks every 15 seconds. When an owner message has
waited unacknowledged and no session is live, it starts Claude Code headless
in a worktree of its own, and the woken session's start briefing takes the
message.*

The coordinator looks every 15 seconds. A wake starts only when all of these
hold:

- the message is yours (sent without `--from`), sent on this machine while
  wake was on;
- nobody has acknowledged it, and it has waited `--after-s`;
- no session of the workspace is live, and no wake runs there;
- none was tried for that message before, and the day's limit is not used.

A message from a session, from another machine, or sent before wake was on
never starts one.

## What runs

The coordinator adds a Git worktree of the wake's own,
`STATE/wake-worktrees/WAKE` on a new branch `langspan/wake/WAKE` at your
`HEAD`, with the repository's hooks off. It never works in your tree.

| Part | Detail |
| --- | --- |
| Command | Exactly `claude -p PROMPT`. The prompt names the message ID and the branch, and says not to push, land or merge. |
| Permissions | No trust, bypass, permission or auto-approve flag is passed, so the woken agent can do only what your own Claude Code settings allow unattended. With nobody there to answer, Claude Code refuses any other tool call. |
| Identity | The woken session names its wake from its start hook (`LANGSPAN_WAKE_ID`). |
| The message | Its start briefing gives it your message, quoted and labeled as data. The briefing acknowledges it, so no second wake starts for it. |

## What it leaves

Its work waits on its branch, in its worktree, for you to review, merge or
remove (`git worktree remove`, `git branch -D`). `langspan status` shows the
running or last wake of each workspace:

```text
Workspace demo: "/work/demo"
  wake: claude-code started for m-1 (pid 41822)
```

## When a wake fails

| Failure | Cause |
| --- | --- |
| `host_missing` | The recorded path is gone. |
| `worktree_failed` | The worktree could not be added. |
| `spawn_failed` | The host could not be started. |
| `no_session` | The host ran 120 seconds, or exited, without a session naming its wake. A host that is not signed in ends here. |

The message then waits for a session, as before; it is not retried.

## Check that it worked

Run `langspan status` after a wake should have started. The workspace's line
shows `wake: claude-code started for MESSAGE_ID` with its process ID, or the
failure of the last wake.

## Next steps

- [Recap, notes and messages](recap-notes-and-messages.md)
- [Configuration and limits](configuration-and-limits.md)
- [Desktop notices](desktop-notices.md)
