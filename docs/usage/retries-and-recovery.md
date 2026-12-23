# Retries and recovery

**For:** developers and integrators whose commands, hooks or clients may
time out, restart or run against a different LangSpan version.
**Covers:** how a retry returns its first outcome, which protocol versions the
daemon answers, what an upgrade changes, and what a restart invalidates.
**Before you start:** [start the coordinator](start-the-coordinator.md).

## Retry a request safely

Local coordination mutations and remote enable and disable require
`--request-id`.

```mermaid
sequenceDiagram
    participant C as Client (CLI or hook)
    participant D as Coordinator
    C->>D: command with --request-id R
    D-->>C: outcome (reply lost or timed out)
    C->>D: same command, same R
    D-->>C: the original outcome, replayed
    C->>D: a different command under R
    D-->>C: request_id_conflict
```

*Figure 1. A retry under the same request ID returns the original outcome; a
different command under that ID is refused with `request_id_conflict`.*

| Case | Result |
| --- | --- |
| An identical retry | Returns its original outcome. |
| A different command under the same ID | Returns `request_id_conflict`. |
| A path or transport validation failure | Happens before a receipt is recorded. |
| A lost reply or a timeout | An unknown outcome: retry the original ID and arguments. |

The CLI generates IDs for check and landing records unless `--request-id` is
given. Running a check command again under a new ID runs the command again; a
retry under the same ID on the same combined tree returns the recorded result.

Use `--json` to inspect `replayed`, `generation`, `lease_valid` and the full
outcome. A historical `admitted` response can have `lease_valid: false` after
completion, expiry or restart. It is not a fresh admission. Validity is
observed when the response is produced and cannot fence a later write.

Receipts are kept until [retention](configuration-and-limits.md#retention)
removes them, at the earliest 7 days after they were recorded; a retry after
that is a new request.

## Protocol and schema versions

The current wire protocol is version 10 and the SQLite schema marker version 4
(retention). Upgrade the daemon and clients together. Earlier persisted
records remain readable; a build older than the marker refuses the file.

The daemon also answers earlier clients, without the fields later versions
added:

| Client version | Also without |
| --- | --- |
| 9 | The outline reads (`outlined` in session activity and the `read_outlined` event) that version 10 added. |
| 8 | The above, and the note fields `symbol`, `tags`, `anchor_state` and `tag` that version 9 added (see [Notes about a definition](recap-notes-and-messages.md#notes-about-a-definition) for how an anchored note reaches them). |
| 7 | The above, and the `inflight_partial` that version 8 added to a briefing. |
| 6 | The above, and the briefing memory and context counts version 7 added. |
| 5 | The above, and the `rebased` and `adapted` that version 6 added to a landing. |
| 4 | The above, and the `refusal_outcomes` that version 5 added to a report's counts and the `interface_notice_ids` it added to a briefing. |
| 3 | The above, and the rename fields version 4 added. |

A client asks a daemon of an earlier build again in the version that daemon
names.

- A hook's briefing of changes only is asked of a daemon of version 6 or
  earlier as the full view, which is all that daemon gives; a daemon of
  version 7 or later still gives changes only.
- A daemon without the `confirmed_briefings` capability tells a hook's
  briefing when it decides it, as before. With it, an item is told only once
  the hook confirms it returned it, so a hook that timed out tells it again at
  the next prompt (issue #531).
- A `--rebase` or `--adapt-renames` landing that a daemon of version 5 or
  earlier could not record stops before it pushes, with nothing pushed:
  restart the daemon after upgrading.

### Capabilities

Each request of this build also names, in `capabilities`, the named protocol
capabilities it reads ([ADR 0037](../adr/0037-protocol-capabilities.md)).

- A client that names none gets its version's set, so versions 3 to 10 keep
  their shapes.
- A daemon that knows fewer names answers with the ones it granted, and the
  client asks again once with those.
- A check's `symbol_findings` reach only clients of version 6 or later; an
  earlier daemon records the check without them.
- A version 10 daemon built before capabilities refuses the field: restart it
  after upgrading.

### Event pages for older releases

An event page (`langspan events`, `langspan_events`, `changes`) leaves out the
events whose type the client's release cannot read: releases 0.1.0 to 0.9.0
are served, each with the types in `fixtures/event-types/` for that release.
0.1.0 and 0.2.0 both speak version 3 and get the 53 types 0.1.0 reads.

A client of 0.6.0 or later is told how many were left out, in the frame's
`withheld`; an earlier release cannot read that count and is not told. Such a
page may hold fewer events than asked for, or none while later events remain:
upgrade the client to read them all.

<!-- generated by scripts/gen-docs.py from fixtures/event-types/; edit those files, not this table -->

| Release | Event types it reads | Change from the release before |
| --- | --- | --- |
| 0.1.0 | 53 | the earliest list |
| 0.2.0 | 68 | adds `checkout_run_observed`, `flaky_test_forgotten`, `inflight_delivered`, `interface_dependents_found`, `message_retracted`, `presence_observed`, `presence_set`, `retraction_delivered`, `session_adopted`, `session_seen`, `tests_recorded`, `uncoordinated_changed`, `uncoordinated_delivered`, `workspace_moved`, `workspace_removed` |
| 0.3.0 | 76 | adds `context_added`, `interface_notices_told`, `policy_set`, `refusal_settled`, `told_forgotten`, `trail_recorded`, `trail_taken`, `write_waited` |
| 0.4.0 | 77 | adds `note_anchor_changed` |
| 0.5.0 | 78 | adds `read_outlined` |
| 0.5.1 | 78 | none |
| 0.6.0 | 78 | none |
| 0.7.0 | 78 | none |
| 0.8.0 | 78 | none |
| 0.9.0 | 78 | none |
| 0.9.1 | 78 | none |
| 0.10.0 | 78 | none |
| 0.11.0 | 78 | none |
| 0.12.0 | 79 | adds `reserved` |
| 0.13.0 | 81 | adds `keys_recorded`, `remote_message_delivered` |
| 0.14.0 | 81 | none |
| 0.15.0 | 82 | adds `conflict_table_loaded` |
| 0.15.1 | 82 | none |
| 0.16.0 | 88 | adds `example_recorded`, `example_retired`, `example_shown`, `git_trouble_observed`, `session_limited`, `usage_recorded` |
| 0.16.1 | 88 | none |
| 0.16.2 | 88 | none |
| 0.17.0 | 90 | adds `decided`, `decision_forgotten` |
| 0.18.0 | 90 | none |
| 0.18.1 | 90 | none |
| 0.18.2 | 90 | none |
| 0.19.0 | 90 | none |
| 0.20.0 | 90 | none |
| 0.21.0 | 90 | none |
| 0.22.0 | 97 | adds `wake_answered`, `wake_bound`, `wake_disabled`, `wake_enabled`, `wake_failed`, `wake_finished`, `wake_started` |
| 0.23.0 | 97 | none |
| 0.24.0 | 97 | none |
| 0.25.0 | 97 | none |
| 0.26.0 | 98 | adds `collision_resolved` |
| 0.27.0 | 98 | none |
| 0.28.0 | 98 | none |
| 0.29.0 | 98 | none |
| 0.29.1 | 98 | none |
| 0.29.2 | 98 | none |
| 0.30.0 | 98 | none |
| 0.31.0 | 98 | none |
| 0.31.1 | 98 | none |
| 0.31.2 | 98 | none |
| 0.31.3 | 98 | none |
| 0.31.4 | 98 | none |
| 0.31.5 | 98 | none |
| 0.31.6 | 98 | none |
| 0.32.0 | 98 | none |
| 0.32.1 | 98 | none |
| 0.33.0 | 98 | none |
| 0.34.0 | 98 | none |
| 0.35.0 | 98 | none |
| 0.36.0 | 98 | none |
| 0.37.0 | 98 | none |
| 0.38.0 | 98 | none |
| 0.39.0 | 98 | none |
| 0.40.0 | 99 | adds `handoff_offered` |
| 0.41.0 | 99 | none |
| 0.42.0 | 99 | none |
| 0.43.0 | 99 | none |
| 0.44.0 | 99 | none |
| 0.44.1 | 99 | none |
| 0.45.0 | 99 | none |
| 0.46.0 | 99 | none |
| 0.46.1 | 99 | none |
| 0.47.0 | 99 | none |
| 0.47.1 | 99 | none |
| 0.47.2 | 99 | none |
| 0.48.0 | 99 | none |
| 0.49.0 | 99 | none |
| 0.49.1 | 99 | none |
| 0.50.0 | 108 | adds `session_resumed`, `session_waiting_observed`, `swarm_member_exited`, `swarm_member_joined`, `swarm_member_started`, `swarm_started`, `swarm_stopped`, `task_added`, `task_changed` |
| 0.51.0 | 108 | none |
| 0.52.0 | 111 | adds `swarm_ended`, `swarm_member_rebound`, `swarm_opened` |
| 0.53.0 | 113 | adds `swarm_member_requested`, `swarm_member_unstarted` |
| 0.53.1 | 113 | none |
| 0.54.0 | 115 | adds `swarm_join_observed`, `swarm_pane_closed` |
| 0.55.0 | 115 | none |
| 0.56.0 | 115 | none |
| 0.57.0 | 115 | none |
| 0.57.1 | 115 | none |
| 0.57.2 | 115 | none |
| 0.58.0 | 115 | none |
| 0.59.0 | 115 | none |
| 0.59.1 | 115 | none |
| 0.59.2 | 115 | none |
| 0.60.0 | 115 | none |
| 0.61.0 | 115 | none |
| 0.62.0 | 115 | none |
| 0.63.0 | 116 | adds `headless_member_joined` |
| 0.64.0 | 116 | none |
| 0.64.1 | 116 | none |
| 0.65.0 | 116 | none |
| 0.65.1 | 116 | none |
| 0.65.2 | 116 | none |
| 0.66.0 | 116 | none |
| 0.67.0 | 116 | none |
| 0.67.1 | 116 | none |
| 0.67.2 | 116 | none |
| 0.67.3 | 116 | none |
| 0.67.4 | 116 | none |
| 0.67.5 | 116 | none |
| 0.68.0 | 116 | none |
| 0.68.1 | 116 | none |
| 0.69.0 | 116 | none |
| 0.70.0 | 116 | none |

<!-- end generated -->

### Fields added without a new version

A client of 0.6.0 or later (`tolerant_responses`) ignores a field it does not
know in a response and in the objects only responses carry, so a later daemon
can add one there without a new version
([ADR 0015](../adr/0015-version-tolerance.md)). Requests and events stay
strict. The response fields added since 0.6.0 without a new version, and what
an earlier client gets instead:

| Field | Release | An earlier client |
| --- | --- | --- |
| `call_breaks`'s `callers` | 0.8.0 | is sent the answer without it (`rename_holds`) |

## Mixed versions after an upgrade

LangSpan never downloads or replaces its own binary and makes no update
check.

| To | Do |
| --- | --- |
| Upgrade | Use a new release archive, checked as in [Verify the binary](../install.md#verify-a-download), or rebuild from source. |
| Upgrade with Homebrew | `brew update && brew upgrade langspan`; without `brew update`, Homebrew may not see the tap's new release ([Homebrew](../install.md#use-homebrew)). |
| Roll back | Keep the previous archive. |

The earlier build reads the store only until the later one records an event
kind or field it doesn't know, which can happen within minutes. From then on
an earlier build that has [ADR 0038](../adr/0038-store-rollback.md) refuses
with one line naming the build to start instead; releases up to 0.5.1 stop
with `invalid persisted event at sequence N`.

To recover, start the later build again. If you must stay on the earlier build,
stop the coordinator, move only these files out of the state directory:
`state.sqlite3`, and `state.sqlite3-wal` and `state.sqlite3-shm` if present
(keeping `config.json`, `graph.sqlite3`, and landing state intact). Then
restart; this discards coordination history and starts with an empty store. A
`config.json` key the earlier build doesn't know also stops it; remove the
key. A landing or dispatch state file the earlier build can't read stops the
command that reads it with one line naming that file; move only that file
aside, or start the later build again.
[ADR 0038](../adr/0038-store-rollback.md) is the compatibility policy.

### Upgrading from before 0.53.0

Stores last written by LangSpan before `0.53.0` (including stores with no
`newest_writer` record from before `0.6.0`, schema version below 4 from before
`0.2.0`, or an unfinished `0.53` upgrade missing `events.digest` or
`chain_gaps`) are no longer upgraded in place. On startup the coordinator
checks the store read-only and refuses it with one line naming the version that
last wrote it and the store file path, leaving `state.sqlite3` and
`state.sqlite3-wal` untouched. To proceed, stop the daemon, move only these
files out of the state directory: `state.sqlite3`, and `state.sqlite3-wal` and
`state.sqlite3-shm` if present — keeping `config.json`, `graph.sqlite3`, and
landing state intact — and restart to start with an empty store.

Stores last written by `0.53.0` or later open normally. Each store records its
`newest_writer` and a best-effort `oldest_writer` marker (`langspan doctor`
reports them as `Store writers: oldest …, newest ….`, or reports a problem with
the refusal reason for stores below the floor); an existing `0.53.0` or
`0.54.0` store opened without an `oldest_writer` marker records `unknown,
before 0.55`. Pre-0.55 builds do not lower `oldest_writer` on rollback.

### Find a coordinator that runs the old binary

After an upgrade, a coordinator started before it keeps running the old
binary while hooks start the new one. `langspan doctor` asks the coordinator
for its version and reads the version recorded in each executable that an
installed hook or MCP entry names, without running it:

```text
$ langspan doctor --root /work/app
ok Coordinator version 0.4.0, process 4242.
FIX Hooks (claude-code) in /work/app, MCP server (claude-code) in /work/app/.mcp.json: /opt/homebrew/opt/langspan/bin/langspan, version 0.5.0; the coordinator, version 0.4.0, is older than this binary; restart it: `launchctl kickstart -k gui/501/dev.langspan.coordinator` (do it between agents' turns: a restart ends the leases they hold, and each session is coordinated again when it next acts).
```

A version difference, or an executable that records no version (a build from
before this check, or not LangSpan), needs attention and makes `doctor` exit 1.
Without a login service the fix names `kill PID` and `langspan daemon`;
`doctor` restarts nothing itself.

## Before restarting a stuck coordinator

If the socket accepts connections but requests time out, pause new landings.
Save the daemon log tail and a stack sample while the process is still stuck.
On macOS, use `sample PID 5 -file sample.txt` with the coordinator's PID.
Copy the last few hundred lines of `daemon.log` from the configured state
directory; each record starts with `at`, the UTC time it was written to the
millisecond, so the lines show how long a stop or start took. Keep both files in a private evidence directory outside it. Record
the time, load and outstanding operations. Restarting ends every session's
leases and loses the blocked stacks. [Incident #1247](https://github.com/Langspan/LangSpan.dev/issues/1247)

If every checkout read gives `EPERM` on macOS, try reading the same path
from Terminal. If that fails too, check Privacy & Security for the affected
app's Files and Folders permission, including Removable Volumes. Review
Full Disk Access if the app needs it. After restoring the required access,
restart affected processes and verify a read at the same path. If a worker
ended with uncommitted work, inspect its diff and adopt its lines when
continuing its task. [Adopting an ended session](commits-in-a-shared-checkout.md)

## After a daemon restart

A daemon restart advances the generation and invalidates outstanding grants.
Sessions and intents remain visible as stale.

```mermaid
flowchart LR
    Restart["Daemon restarts"] -->|"generation advances"| Stale["Grants invalid,<br/>sessions stale"]
    Stale -->|"register with a new request ID"| Back["Session attached"]
    Back -->|"refresh intent"| Ok["Admitted again"]
```

*Figure 2. After a restart, reattach with a new registration request ID, then
refresh intent explicitly.*

Process liveness observations never renew an admission or replace this
recovery step.

## When a session counts as current

A session counts as current for peers' briefings, the status line and the
dashboard while all of these hold:

- it is in this generation;
- it is not ended and not known to have exited;
- its newest edit, prompt or hook run is at most 30 minutes old.

Any hook run that reaches the daemon counts: reads, failed tool calls, tool
batches, stops and shell commands included. The daemon records one
`session_seen` event per session at most every 30 seconds.

`langspan status` prints each session's last hook run and process
observation. Its `--json` form and `langspan_status` give them as
`summary.last_hook_age_ms` and `state.session_liveness`. Process observations
are made on Linux and macOS for Claude Code, Codex, Antigravity and Grok Build.
When a host witnessed alive exits, the daemon ends its session and completes its
active leases. Peers can then adopt its uncommitted lines. A probe that
fails, or of another user's process, records `unknown`, which does not drop a
session.

## CLI exit codes

| Code | Meaning |
| --- | --- |
| `0` | Successful result. |
| `1` | Error or unavailable coordination, or a failed check. |
| `2` | Conflict or refused push. |
| `3` | An inactive historical admission, or a partial `commit --mine`. For a partial commit, read the reason for each refused hunk. |
| `4` | Stale source or unread lines. |
| `5` | Inconclusive check. |
| `6` | Not ready to land. |
| `7` | The landing pushed nothing. The push turn was busy, the line was full or stopped, or the wait timed out or was canceled. If the line stopped, the result says whether your commits were queued. |
| `8` | Pushed but not recorded. |
| `9` | Whether a push happened is not known. |

The stale result applies to versioned hook requests, including those sent
through `request JSON`; the plain `admit` command does not compare versions.
Hook processes exit `0` and convey denials through their JSON reply.

## Check that it worked

Run the same command again with the same `--request-id` and `--json`. The
outcome is the first one, with `replayed` set. After an upgrade, `langspan
doctor` exits 0.

## Next steps

- [Configuration and limits](configuration-and-limits.md)
- [Checks and landing](checks-and-landing.md)
