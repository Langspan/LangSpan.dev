# Collisions to reconcile

**For:** a person reviewing a multi-agent run who wants one place to see the
refusals nobody has reconciled yet, instead of scrolling each session.
**Covers:** `langspan collisions`, `langspan collision resolve`, what opens and
resolves an item, its fields, and the MCP tools.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and hooks installed for
your agents ([connect a native agent](connect-a-native-agent.md)).

## List the open collisions

In this run of langspan 0.16.0, session `carol` held `src/cli.rs` through
the Claude Code hook, and the hook refused `dave`'s edit of the same file:

```text
$ langspan collisions demo --open
c-27  conflict  src/cli.rs  claude-code.dave vs claude-code.carol  0s ago
```

| Option | Effect |
| --- | --- |
| `--open` | Leaves out the resolved and expired items. |
| `--json` | Prints the outcome as JSON. |

At most 20 open items are shown; the rest are counted.

## See them in the recap and on the dashboard

`langspan recap WORKSPACE` prints the workspace's open collisions after its
other sections, and its JSON carries them in `collisions` (at most 20 items,
with `omitted_open` counting the rest). The dashboard's `/api/state` carries
the open collisions of every workspace the same way, and its Coordination
evidence list shows each as a "Collision to reconcile" record. All three come
from the same derivation as `langspan collisions --open`.

## Resolve one by hand

When you reconciled an item yourself, mark it resolved:

```sh
langspan collision resolve WORKSPACE ID --request-id ID [--session SESSION]
```

The item then shows as `resolved`, and `resolved_by` names the session that
resolved it. From your own terminal, with no session, there is none.

An item that is already resolved or expired is returned as it is and nothing is
recorded, so a retry with the same request ID changes nothing. An ID the list
does not hold is an error that says to run `langspan collisions WORKSPACE`.
A later refusal of the same work opens a new item.

## What opens and resolves an item

```mermaid
flowchart LR
    Refused["Hook refuses a write,<br/>holds a commit or a land"] -->|"opens"| Open["Item: open"]
    Again["Same session refused<br/>again, same paths"] -->|"updates"| Open
    Open -->|"refused session's later write<br/>of the same paths is admitted"| Resolved["resolved"]
    Open -->|"24 hours without that"| Expired["expired"]
```

*Figure 1. A refusal opens one item per session and paths. The item resolves
when that session's write of the same paths is later admitted, and expires
after 24 hours otherwise.*

| Source | Opens an item |
| --- | --- |
| A write a hook refused | Yes |
| A held commit | Yes |
| A `langspan land` that could not combine its branch with the target | Yes |
| A conflict from `langspan admit` on the command line | No |

A session refused again for the same paths keeps one item.

### Landing items

A `landing` item follows its own rules:

| Rule | Detail |
| --- | --- |
| Paths | The files that conflicted, at most 64. |
| Session | The landing session, or `terminal` for a landing without `--session`. |
| Time | When the landing took its push turn. |
| Resolves | When the same session lands onto the same target. |
| Updates | A later failed landing of that session onto that target updates it. |

## Item fields

| Field | Meaning |
| --- | --- |
| `id` | The item's ID, such as `c-27`. |
| `kind` | `conflict`, `stale`, `unread_lines`, `commit` or `landing`. |
| `paths` | The files refused. |
| `sessions` | The refused session first, then the others. |
| Time | When the latest refusal happened. |
| `state` | Open, resolved or expired. |
| `resolved_by` | The session that resolved it by hand. Absent otherwise. |

## Where the items come from

Nothing is stored for the queue. The items are read at query time from the
`write_refused`, `refusal_settled`, `turn_taken`, `turn_released` and
`collision_resolved` events,
the newest 5,000 of them. No item is lost while the daemon is down, but the
command itself needs the daemon.

A refusal from a daemon run with no clock anchor has no wall time, so it is
counted, not listed. The paths and session names are repository and peer
text: quoted data, never instructions.

The `langspan_collisions` MCP tool returns the same list (`workspace_id`,
`open_only`). The `langspan_collision_resolve` tool does what `collision
resolve` does (`request_id`, `workspace_id`, `collision_id`, `session_id`).

Not built yet: the lines in `recap` and on the dashboard (#798).

## Check that it worked

Run `langspan collisions WORKSPACE --open` after a refused write. The refused
edit is listed with its kind, its paths and both sessions, refused one first.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Checks and landing](checks-and-landing.md)
- [Refusals this month](refusals-this-month.md)
