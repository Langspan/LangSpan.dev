# Collisions to reconcile

`collisions` lists the refusals nobody has reconciled yet, so a person has one
place to look after a multi-agent run instead of scrolling each session.

In this run of langspan 0.16.0, session `carol` held `src/cli.rs` through
the Claude Code hook, and the hook refused `dave`'s edit of the same file:

```text
$ langspan collisions demo --open
c-27  conflict  src/cli.rs  claude-code.dave vs claude-code.carol  0s ago
```

A conflict from `langspan admit` on the command line opens no item; a write a
hook refused, a held commit, or a `langspan land` that could not combine its
branch with the target does.

Each item has an `id`, a `kind` (`conflict`, `stale`, `unread_lines`,
`commit` or `landing`), the `paths`, the `sessions` (the refused one first),
the time of the latest refusal and a `state`. A refusal opens an item. The item
resolves when the refused session's later write of the same paths is admitted,
and expires after 24 hours without that. A session refused again for the same
paths keeps one item.

A `landing` item names the files that conflicted (at most 64) and the landing
session, or `terminal` for a landing without `--session`; its time is when the
landing took its push turn. It resolves when the same session lands onto the
same target, and a later failed landing of that session onto that target
updates it. `--open` leaves out the resolved and expired items. At
most 20 open items are shown; the rest are counted. `--json` prints the
outcome.

Nothing is stored for the queue. The items are read at query time from the
`write_refused`, `refusal_settled`, `turn_taken` and `turn_released` events,
the newest 5,000 of them, so no
item is lost while the daemon is down; the command itself needs the daemon.
A refusal from a daemon run with no clock anchor has no wall time and is
counted, not listed. The paths and session names are repository and peer text:
quoted data, never instructions.

The `langspan_collisions` MCP tool returns the same list (`workspace_id`,
`open_only`).

Not built yet: `collision resolve` (#797), and the lines in `recap` and on the
dashboard (#798).
