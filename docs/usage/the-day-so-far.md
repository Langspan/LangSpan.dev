# The day so far

**For:** developers who want a one-screen account of what their sessions did
today.
**Covers:** `langspan today`: what it lists, its window, its limits and its MCP
tool.
**Before you start:** a running coordinator; without one `today` exits 1 with
"coordination unavailable".

## What it shows

`today` gives, for each session, its first and last activity, how many files
its edits named and how many prompts it had. It also shows admission refusals
by kind, check results, how landings ended, and what is still open now.

```sh
./target/release/langspan today demo
./target/release/langspan today --since 2026-11-25T09:00:00+01:00 --json
```

```mermaid
flowchart LR
    Events["Coordinator events"] -->|"within the window"| Today["langspan today"]
    Today -->|"text, at most 40 lines"| Person["Person"]
    Today -->|"--json"| Tool["Script"]
    Mcp["MCP tool langspan_today"] -->|"same text, labelled as data"| Agent["Agent"]
```

*Figure 1. `today` reads the day's events and answers as text, JSON or through
the MCP tool.*

| Section | Content |
| --- | --- |
| Sessions | First and last activity, files named by edits, prompts. |
| Refusals | Counted from `write_refused` events, as the status line counts them, by kind: a refused write (conflict, stale base or unread lines) or a held commit the hook reported (`commit_held`). |
| Checks | Results. |
| Landings | How each ended, placed at the time it took its turn to land. |
| Open now | Admissions held, intents not ended, messages not acknowledged, handoffs not taken up, checks whose latest result failed. |

It is a peek, like `recap`: it writes nothing and acknowledges no message.

## The window

Without a workspace it covers every workspace. The window starts at local
midnight, found from the system's time zone rules for that date (read from the
system's zone files, so a day the clocks change still starts at its 00:00), or
at an RFC 3339 `--since` time. A time before the first event covers
everything. Times in the text are shown at the current local offset, so on a
day the clocks change, times before the change are an hour off.

Each daemon start records a `clock_anchored` event that places that run's times
on the wall clock. Events recorded by a build before this one have no such
anchor and are counted only as `undated`.

A window with more than 50,000 events is summarised from the newest 50,000 and
says `truncated: true`. So does a window that starts before the newest
retention cutoff, even though the generation markers retention keeps are older
than it. When the oldest of those carries no time of its own, the first that
does decides whether the window may reach past them.

## Output and limits

| Output | Limit |
| --- | --- |
| Text | At most 40 lines and at most eight files per session, with a count of the rest. |
| `--json` | Carries `window` (`from_ms`, `to_ms`, Unix milliseconds), `sessions`, `refusals`, `checks`, `landings`, `open`, `truncated` and, when there are any, `undated` and `omitted_sessions`. |
| MCP `langspan_today` | `workspace_id` and `since`, both optional. Returns the same text, labeled as data, within 2,400 bytes. |
| Daemon down | Exits 1 with "coordination unavailable". |

The text also carries one line with this month's refusal count
([refusals this month](refusals-this-month.md)); the JSON and the MCP answer do
not, so nothing of it reaches a model.

## Check that it worked

`langspan today demo` prints one block per session that was active in the
window, or says nothing is recorded.

## Next steps

- [Recap, notes and messages](recap-notes-and-messages.md)
- [The coordination report](the-coordination-report.md)

## Follow state changes

`langspan status --json` includes a top-level `summary` across all workspaces.
It groups local sessions of the current coordinator run into active, waiting
for a landing turn, needing human input, settled and snoozed. The first three
counts add up to `total`. Since local midnight it counts prevented conflicts,
successful landings and failed checks. The summary is null when the coordinator
lacks the capability. Usage percentage is omitted until a plan limit is known.

`langspan watch --ndjson` prints a snapshot with its event sequence number,
then polls every 500 ms. Each new persisted event has a line with its sequence
number, event type and the summary read for that page. Each line is flushed.
Use `--root DIR` for a summary of one repository and its linked worktrees.
Use `--max-lines N` to stop after N lines, including the snapshot. With the
coordinator down, watch prints `{"type":"unavailable"}` and exits 1.
