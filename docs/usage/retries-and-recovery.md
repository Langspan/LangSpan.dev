# Retries and recovery

**For:** developers and integrators whose commands, hooks or clients may
time out, restart or run against a different LangSpan version.
**Covers:** how a retry returns its first outcome, which protocol versions the
daemon answers, what an upgrade changes, and what a restart invalidates.
**Before you start:** [start the coordinator](start-the-coordinator.md).

## Retry a request safely

Coordination mutations require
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
removes them, at the earliest 7 days after they were recorded, or 1 day for
registrations, briefings and the daemon's own scans; a retry after that is a
new request. A briefing or scan that changed nothing keeps no
receipt: its retry is answered from the state as it is then, and so is a retry of
a hook's briefing whose output was confirmed.

## Protocol and schema versions

The current wire protocol is version 10 and the SQLite schema marker version 5. The daemon answers version 10 only, which every release since
0.5.0 speaks. After an upgrade restart the daemon: a process of the build
before that still runs keeps working with it, and a client whose request an
older daemon cannot read says so and asks for the restart.

Each request names, in `capabilities`, the protocol features the client knows
([ADR 0037](../adr/0037-protocol-capabilities.md)). The daemon sends every
client the whole answer. A client ignores a field it does not know in a
response, and reads an event of a type it does not know as an opaque one
([ADR 0015](../adr/0015-version-tolerance.md)); requests stay strict.

## Mixed versions after an upgrade

LangSpan never downloads or replaces its own binary and makes no update
check.

| To | Do |
| --- | --- |
| Upgrade | Use a new release archive, checked as in [Verify the binary](../install.md#verify-a-download), or rebuild from source. |
| Upgrade with Homebrew | `brew update && brew upgrade langspan`; without `brew update`, Homebrew may not see the tap's new release ([Homebrew](../install.md#use-homebrew)). |
| Roll back | Keep the previous archive. |

A build before schema marker 5 stops at a store that a later one opened,
before it reads or writes anything there. With the same marker, the earlier
build reads the store only until the later one records an event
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
key. A landing state file the earlier build can't read stops the
command that reads it with one line naming that file; move only that file
aside, or start the later build again.
[ADR 0038](../adr/0038-store-rollback.md) is the compatibility policy.

### Upgrading from before 0.70.0

A store last written by a release before `0.70.0`, or that names no release, is
refused at startup with one line naming the version that last wrote it and the
store file path; `state.sqlite3` and `state.sqlite3-wal` stay untouched. Start
`0.70.0` once on it, then this build: nothing is lost. `0.70.0` opens stores of
`0.53.0` or later. To begin again instead, stop the daemon,
move only `state.sqlite3`, and `state.sqlite3-wal` and `state.sqlite3-shm` if
present, out of the state directory, keeping `config.json`, `graph.sqlite3`,
and landing state intact, and restart.

Each store records its `newest_writer` and `oldest_writer`; `langspan doctor`
reports them as `Store writers: oldest …, newest ….`, or the refusal reason for
a store below the floor.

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

A session counts as current for peers' briefings, the status line and
`status` while all of these hold:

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
