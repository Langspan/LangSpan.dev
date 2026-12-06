# The coordination report

**For:** developers and team leads who want to know how each host kind follows
coordination.
**Covers:** `langspan report`: the counts per session and host kind, what a
session did after a refusal, the window, the output and its limits.
**Before you start:** a running coordinator; without one `report` exits 1 with
"coordination unavailable".

## What it shows

`report` shows, for each session and in total for each host kind, how it
followed coordination. It answers whether a new host version or model still
reads before editing, declares and ends intent, and what it does after a
refusal.

```sh
./target/release/langspan report demo
./target/release/langspan report demo --since 2027-03-01T00:00:00Z --json
```

The text looks like this (the figures are an example, not a measurement):

```text
Coordination report for demo, since 2027-03-01T00:00:00Z
host         sessions  edits  base_unknown  shell_after  reads  intents set/ended/open  refusals  retried_unchanged  briefings  observed without admission
claude-code  6         88     0 of 88       5            61     12/11/1                 7         1 of 7             40         2
codex        4         41     9 of 41       14           -      3/3/0                   5         3 of 5             22         0
Refusals by kind: claude-code 5 conflict, 2 stale_base; codex 5 stale_base
Refusal outcomes: claude-code 3 adapted, 2 waited, 1 abandoned; codex 2 adapted, 3 unknown_read
```

```mermaid
flowchart LR
    Events["Recorded events in the window"] -->|"counted per session"| Report["langspan report"]
    Report -->|"text or --json"| Person["Person"]
    Mcp["MCP tool langspan_report"] -->|"same text, labelled as data"| Agent["Agent"]
    Report -->|"rows per host kind"| Totals["Host totals"]
```

*Figure 1. `report` counts recorded events per session and per host kind; the
MCP tool returns the same text.*

## The counts

Each row counts recorded events in the window.

| Field | What it counts |
| --- | --- |
| `edits_admitted` | Tool calls a hook had admitted before they ran. |
| `edits_base_unknown` | Of those, admissions with a file whose version was not compared, because no read or earlier version of it was recorded. A Codex session's first edit of an existing file is one, since Codex reports no reads. |
| `edits_observed_unadmitted` | Successful non-shell edits whose observation names at least one changed path and has no matching admission (`NotAdmitted`). Each edit counts once, however many paths it changed. |
| `shell_writes_after` | Shell runs whose changed files were seen only after the command ran, because no admission covered them first ([ADR 0011](../adr/0011-shell-writes.md)). |
| `reads_reported` | Completed reads the host reported. |
| `intents_set`, `intents_ended`, `intents_left_open` | Intents declared and ended; `intents_left_open` counts sessions that ended with an intent still set, including an intent set before the events read. |
| `refusals` | `write_refused` events by kind, as [`today`](the-day-so-far.md) counts them. |
| `retried_unchanged` | Refusals followed by an admission of the same session's identical tool call (same input digest), under a new tool-call ID. A second delivery of the refused call itself is answered from its receipt and is not counted. |
| `briefings_delivered` | Briefings delivered. |
| `refusal_outcomes` | What the session did after its edit refusals (roadmap H9), described next. |

## What a session did after a refusal

Each `conflict`, `stale_base` or `unread_lines` refusal in the window opens
one outcome for its session, kind and path set. Further refusals of the same
set before it settles join it, so three refusals of one file are one outcome.
The next relevant event of that session settles it, once.

```mermaid
flowchart LR
    Refusal["Edit refused"] -->|"opens one outcome"| Open["pending"]
    Open -->|"read, then write"| Adapted["adapted"]
    Open -->|"holder's admission ended, then write"| Waited["waited"]
    Open -->|"identical call, no read"| Retried["retried_unchanged"]
    Open -->|"session ended or 30 minutes"| Abandoned["abandoned"]
```

*Figure 2. A refusal opens a pending outcome; the session's next relevant event
settles it as one of these.*

| Outcome | Meaning |
| --- | --- |
| `waited` | A conflict whose holder's admissions of the refused files ended (completed or expired, or the coordinator restarted), after which the session wrote one of them. |
| `adapted` | The session reported a read of a refused file and then wrote one, or wrote one with a call that differs from every refused call. |
| `retried_unchanged` | The session wrote a refused file with a call identical to a refused one (same input digest), or with a shell command, and reported no read in between. A stale refusal lets the identical call through once; a conflict keeps refusing it while the holder holds the file. |
| `unknown_read` | As `retried_unchanged`, on a host that reports no reads (Codex), so a read may have come first. A Codex call that differs from the refused one is `adapted`. |
| `abandoned` | The session ended, or wrote none of the refused files within 30 minutes of the latest refusal. |
| `unknown` | The events cannot tell, because the refusal was recorded by a build that kept no input digest and the later call differs, or because the conflicting holder's admission is not among the events read. |
| `pending` | Not settled yet. This is not an outcome. |

A write is a hook's admission of a tool call or a shell command seen changing
the file. Outcomes are derived from recorded events each time the report runs,
never from model text, and nothing is stored, held or sent to a model because
of one. A held commit opens none.

The window is checked against wall times placed as `today` places them: an
admission carries no time of its own, so it is placed at the timed event before
it, normally the session's previous hook event or prompt.

## How to read the figures

`langspan status` shows the edits observed without admission for each listed
session with recorded activity in the current daemon generation. The report
counts them across its requested window. An older daemon omits the field.
A missing callback or a failure to save the observation can hide an edit.
The count cannot tell you why the edit lacked admission or what share of
all edits had admission.

A share is always shown beside the count it is out of (`9 of 41`); no field is
a bare rate. A field a host cannot report is shown as `-` and listed under
`not_reported` in that host's total (Codex: `reads_reported`), so its zero is
not read as behavior. The counts say nothing about time or rework saved.

Hosts are `claude-code`, `codex`, `cursor` and `other` (a session whose ID
names none of them, earlier Gemini CLI sessions included).

## The window and the output

Without `--since` the report covers every recorded event. Events are placed in
wall time as `today` places them, and those of a build before `clock_anchored`
are counted only as `undated`.

| Output | Detail |
| --- | --- |
| Sessions listed | At most 16, earliest first. The host totals include every session; the rest are counted in `omitted_sessions`. |
| `--json` | `window`, `hosts` (each with `sessions`, `counts` and `not_reported`), `sessions` (`session_id`, `host`, `counts`), `truncated` and, when there are any, `omitted_sessions`, `covered_from_ms`, `undated` and `partial`. `counts` carries `refusal_outcomes` only when it holds an outcome. |
| MCP `langspan_report` | `workspace_id`, and `since`, optional. Returns the same text, labelled as data, within 2,400 bytes: session rows are left out, last first, until it fits, and the host totals keep them. |
| Daemon down | Exits 1 with "coordination unavailable". |

A window with more than 50,000 events is counted from the newest 50,000 and
says `truncated: true`, with `covered_from_ms`, the wall time those events
start at. So does a window that starts before the newest retention cutoff, with
`covered_from_ms` no earlier than that cutoff.

Each session's workspace and open intent where those events start come from at
most the newest 10,000 intent and registration events before them. When an
event in the window needed an older one, it is left out of every count and the
report says `partial: true` ("Partial: ..." in the text). The report is a read:
it refuses, holds and acknowledges nothing.

## How the daemon reads it

```mermaid
flowchart LR
    Request["langspan report"] -->|"asks"| Daemon["Coordinator"]
    Daemon -->|"one snapshot of the log"| Reader["Read-only connection<br/>on its own thread"]
    Reader -->|"counts"| Request
    Daemon -->|"admits edits meanwhile"| Admit["Admission thread"]
```

*Figure 3. A report is read from one snapshot on a thread apart from the one
that admits edits.*

The daemon reads a report on its own read-only connection, so a report of a
long history never delays an admission. Its window ends when that snapshot is
taken, so a report that waited for another includes the work done meanwhile.
Up to four reports wait behind the one being read; one more is refused with
`report_busy` ("ask again when they finish").

## Check that it worked

`langspan report demo` prints one row per host kind, with each share beside the
count it is out of.

## Next steps

- [The day so far](the-day-so-far.md)
- [Refusals this month](refusals-this-month.md)
- [Retries and recovery](retries-and-recovery.md)
