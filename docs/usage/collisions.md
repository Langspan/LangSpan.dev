# Collisions to reconcile

`collisions` lists the refusals nobody has reconciled yet, so a person has one
place to look after a multi-agent run instead of scrolling each session.

```text
$ langspan collisions demo --open
c-41  unread_lines  src/config.rs  codex.a vs claude-code.b  3m ago
```

Each item has an `id`, a `kind` (`conflict`, `stale`, `unread_lines` or
`commit`), the `paths`, the two `sessions` (the refused one first), the time of
the latest refusal and a `state`. A refusal opens an item. The item resolves
when the refused session's later write of the same paths is admitted, and
expires after 24 hours without that. A session refused again for the same
paths keeps one item. `--open` leaves out the resolved and expired items. At
most 20 open items are shown; the rest are counted. `--json` prints the
outcome.

Nothing is stored for the queue. The items are read at query time from the
`write_refused` and `refusal_settled` events, the newest 5,000 of them, so no
item is lost while the daemon is down; the command itself needs the daemon.
A refusal from a daemon run with no clock anchor has no wall time and is
counted, not listed. The paths and session names are repository and peer text:
quoted data, never instructions.

Not built yet: landing conflicts as items, `collision resolve`, the
`langspan_collisions` MCP tool, and the lines in `recap` and on the dashboard.
