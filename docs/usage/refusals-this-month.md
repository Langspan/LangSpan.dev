# Refusals this month

**For:** developers who want to know how often LangSpan refused a write, a
commit or a landing in one local month.
**Covers:** `langspan count`, how refusals are counted, its `--json` fields
and when no count is shown.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)).

## Count the refusals

`count` says what LangSpan did, never what it is assumed to have saved. Every
answer carries the line "A refusal is not proof of avoided rework."

```text
$ ./target/release/langspan count --month 2027-03
March 2027: 17 refusals (9 conflict, 5 stale_base, 2 unread_lines, 1 commit_held, 0 landing_held, 0 rename_held)
By workspace: app 12, web 5
Retried and let through: 3 (the same session was admitted on the same files afterwards).
6 repeat(s) of a refusal by the same session, kind and files on the same day are not counted again.
A refusal is not proof of avoided rework.
```

Without `--month YYYY-MM`, it counts the current local month. The local page
(`langspan dashboard`) shows the same count for the current month, and its
`/api/state` view carries it as `refusals_this_month`.

## How refusals are counted

```mermaid
flowchart LR
    Events["write_refused events<br/>of every workspace"] -->|"read at query time"| Month["Refusals in the<br/>local month"]
    Month -->|"once per session, workspace,<br/>kind and paths per day"| Count["refusals"]
    Month -->|"the same again that day"| Repeats["repeats"]
    Count -->|"later admitted on the same files"| Retried["retried_through"]
```

*Figure 1. `count` reads the refusal events when asked, counts each refused
edit once per local day, and reports the rest as repeats.*

Refusals are the `write_refused` events of every workspace on this machine,
read at query time; nothing is stored for the count. A refusal is counted once
per session, workspace, kind and path set per local day. A session refused
again and again for the same edit is one refusal; the others are reported as
`repeats`.

Months and days are local. Each day starts at its own local midnight, found
from the system's time zone rules for that date, as `today` does. A refusal at
02:30 UTC on 1 April is April in UTC and March in New York.

| Kind | Meaning |
| --- | --- |
| `conflict` | Another session held the file or an overlapping region. |
| `stale_base` | The file changed after the session last read it. |
| `unread_lines` | The edit would change lines another live session wrote, unread. |
| `commit_held` | A commit would take another live session's changes. |
| `landing_held` | A landing `land` held while the integration branch was red. |
| `rename_held` | A write held once because it renamed or removed a name other worktrees' uncommitted files still used. Its repeat goes through and is not counted there. |

`retried_through` counts refusals whose session was later admitted on the same
files, among its next 16 admissions after its last repeat. A held commit or
landing has no admission and is never counted there.

## JSON fields

`--json` prints these fields:

| Field | Meaning |
| --- | --- |
| `month` | The month counted. |
| `from_ms`, `to_ms` | The window, in Unix milliseconds. |
| `refusals` | The total. |
| `by_kind` | `conflict`, `stale_base`, `unread_lines`, `commit_held`, `landing_held` and `rename_held`, which add up to `refusals`. |
| `by_workspace` | At most 64; the rest are in `omitted_workspaces`. |
| `retried_through` | Refusals later admitted on the same files. |
| `repeats` | Repeats not counted again. |
| `truncated` | `true` when the month may reach past the newest 20,000 refusal records, the most one count reads. |
| `undated` | Only when there are any: refusals recorded by a run without a clock anchor, in no month. |
| `retained_since_ms` | When the month starts before the history a compaction kept: that cutoff. |

## Incomplete and missing counts

| Case | Result |
| --- | --- |
| `truncated: true` | The line in `today` and on the local page ends with "(truncated: counted from the newest 20000 refusal records only)". |
| `retained_since_ms` present | The line says "(incomplete: retention removed the records from before ...)". The refusals of that part are gone, so the total is not the month's complete count. |
| A local day start could not be read from the time zone rules | No count is shown: `count` exits 1, and `today` and the local page say the count could not be read. |
| The daemon is down | `count` exits 1 with "coordination unavailable"; no earlier figure is kept or shown. |

## Check that it worked

Run `langspan count`. It prints the current month's total, by kind and by
workspace, and ends with "A refusal is not proof of avoided rework."

## Next steps

- [Coordination policies](coordination-policies.md)
- [The day so far](the-day-so-far.md)
- [The live dashboard](the-live-dashboard.md)
