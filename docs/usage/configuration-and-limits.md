# Configuration and limits

**For:** owners who tune a coordinator, and anyone who wants to know a limit.
**Covers:** `config.json` and its ranges, message and request limits, the
commands that need an owner grant, subscriptions and the loopback WebSocket,
retention and compaction, and checking and replaying the event log.
**Before you start:** a state directory
([start the coordinator](start-the-coordinator.md)); most settings are read
when the coordinator starts.

## The configuration file

Optional `config.json` in the state directory must be owner-only (`0600`):

```json
{"io_timeout_ms":2000,"request_timeout_ms":4000,"max_clients":32,"auto_check_debounce_ms":2000,
 "flaky_rerun_max_s":30,"host_check_ms":3600000,"notify":false,"notify_sound":false,
 "notify_kind_interval_ms":300000,"notify_hourly_limit":10,"notify_handoff_after_ms":600000,
 "recent_window_ms":14400000,"outline_min_lines":1500,"outline_min_bytes":65536}
```

```mermaid
flowchart LR
    File["config.json<br/>owner-only, 0600"] -->|"read at start"| Daemon["Coordinator"]
    File -->|"read again per use"| Again["notify settings, owner_grants, tokens"]
    Daemon -->|"out of range or older build"| Refuse["Refuses to start"]
```

*Figure 1. The coordinator reads `config.json` when it starts; a few keys are
read again at use. A value out of range stops the start.*

| Key | Range | Meaning and when it is read |
| --- | --- | --- |
| `io_timeout_ms` | 100–5000 ms | Per-frame I/O timeout (default 2000 ms). |
| `request_timeout_ms` | 100–5000 ms | How long a connection waits for the state owner before replying `coordination_unavailable` (default 4000 ms). Keep it below the client's 5 s call limit; at 5000 ms, clients report an I/O deadline instead of the coordinator's answer. |
| `max_clients` | 1–128 | Client count. |
| `auto_check_debounce_ms` | 50–60000 | Debounce of the automatic check. |
| `flaky_rerun_max_s` | 0–3600 | `0`: a failing automatic check is never run again. |
| `host_check_ms` | 100–86400000 | How often the coordinator looks for agent hosts with no LangSpan install. |
| `recent_window_ms` | 60000–86400000 | How far back a starting session's "Recently in this repository" section looks; read when the coordinator starts. |
| `outline_min_lines` | 1–1000000 | With `outline_min_bytes`, the size from which a whole read is [outlined first](source-versions.md#outline-first-for-whole-reads-of-large-files); read when the coordinator starts. |
| `outline_min_bytes` | 1–1048576 | See `outline_min_lines`. |
| `retention_days` | 7–3650, default 7 | Described under [Retention](#retention). |
| `notify_kind_interval_ms`, `notify_handoff_after_ms` | 1000–86400000 | For [desktop notices](desktop-notices.md#desktop-notices). `notify_handoff_after_ms` is read when the coordinator starts. |
| `notify_hourly_limit` | 1–60 | For desktop notices. |
| `notify`, `notify_sound` | on or off | Read again at each notice, as are the two notice limits. |
| `dispatch` | on or off | `langspan dispatch` was removed and this build ignores the key. A loop still running from an older version reads it before each pass, so `false` still stops new starts. After upgrading, end such a loop: find it with `pgrep -fl "langspan.*dispatch run"` and `kill` its process ID. Agents it already started go on until they finish or you stop them. [`langspan swarm start`](start-a-swarm.md) runs several agents at once. |

An older build refuses to start with a `config.json` that has keys it does not
know:

| Build before | Refuses |
| --- | --- |
| Notices | The notice keys. |
| C3 | `recent_window_ms`. |
| A11 | `outline_min_lines` or `outline_min_bytes`. |
| Issue #883 | `dispatch`. |

## Message and request limits

IPC and MCP frames are limited to 64 KiB. The MCP SDK discards oversized input
lines without replying to that line.

| Limit | Value |
| --- | --- |
| Files in one admission | Up to 64 distinct normalized keys, 512 bytes per key. |
| Admission TTL | 1–60000 ms. |
| Intent summary | 2048 bytes. |
| Prompt summary | 512 bytes. |
| Presence record | 1 to 4 paths. |
| Looked-at paths | Each session keeps its 16 most recent. |

Summaries are redacted on receipt, and redaction never makes one longer than
its limit. A summary that would outgrow it keeps its longest redacted prefix
that fits, cut at a character boundary and ending in `[redacted]`, so a summary
within its limit is never refused because it held a secret. Canonical path
checks reject escapes, special files, and observed hard links.

### Large MCP answers

An MCP tool result carries each answer twice, as structured content and as
JSON text that escapes every quotation mark and backslash again. The adapter
measures the whole encoded result and keeps it, with 512 bytes left for the
JSON-RPC envelope, within one frame. An MCP page can therefore be shorter than
the CLI's; the CLI's answers are unchanged.

| Case | What happens |
| --- | --- |
| A page of `langspan_events`, `langspan_changes` or `langspan_status` with `all` that would not fit | It is cut, and the result ends with a text note starting "LangSpan cut this page to fit one MCP reply" that names the `after` to call again with for the rest. |
| The `status` view | It leaves more out instead, counted as the CLI's answer counts it (`summary`, `omitted_items`); every record is in `langspan_status` with `all`. |
| A result no rule can cut, such as an oversized landing report | Replaced by the error `reply_too_large`, which keeps the operation's `exit_code` and outcome; the CLI's `--json` gives the whole answer. |

History is read in bounded pages; large status snapshots remain subject to the
IPC response limit. Git observation also has explicit file, byte, branch, and
deadline bounds; an incomplete scan does not become a complete snapshot. See
[implementation status](../IMPLEMENTATION_STATUS.md) and the
[threat model](../security/threat-model.md) for current coverage, platform
limits, and the cooperative boundary.

## Commands that need the owner's own action

Seven commands make the coordinator act with your own authority beyond
coordination state ([ADR 0039](../adr/0039-caller-authority.md)). It carries
them out only while `"owner_grants": true` is in `config.json`, and otherwise
refuses each one with `owner_grant_off`, an error that says what the command
does and names the setting:

| Command | What it does with your authority |
| --- | --- |
| `langspan check auto WORKSPACE -- COMMAND` | Runs a program after a session's writes. |
| `langspan remote enable` | Sends work metadata to a remote. |
| `langspan graph export` | Writes a file at the path it names. |
| `langspan graph import` | Reads a file at the path it names. |
| `langspan policy set` | Changes the policy every session's admission meets. |
| `langspan workspace remove` | Ends a workspace's sessions, notes and messages. |
| `langspan compact` | Deletes events and receipts. |

```mermaid
flowchart LR
    Cmd["Owner command"] -->|"asks"| Daemon["Coordinator"]
    Daemon -->|"owner_grants is true"| Run["Carries it out"]
    Daemon -->|"setting off, unreadable or invalid"| Refuse["owner_grant_off, nothing recorded"]
```

*Figure 2. The coordinator carries out one of these commands only while
`owner_grants` is true in `config.json`.*

A dry run of `compact`, `workspace remove` or `graph import` is refused too.
On Unix, go to the state directory named in the refusal
(usually `~/.local/state/langspan`).
If `config.json` is missing, create it with mode `0600`:

```sh
(umask 077; set -C; echo '{"owner_grants": true}' > config.json)
```

If you own an existing file with mode `0644`, run `chmod 600 config.json`.
In an existing file, set `"owner_grants": true` and keep your other settings.
Run the owner command, then set `owner_grants` back to `false`.
The coordinator reads the file again for each of these commands, so no restart
is needed, and a refused request records nothing, so the same `--request-id`
works when you run it again.

At your own terminal you don't need to edit the file. When one of these
commands is refused and stdin, stdout and stderr are all a terminal,
`langspan` asks once, naming the command and what it does. Type `yes` to carry
out that one request. Your answer is written owner-only to an
`owner-confirm-*.json` file in the state directory. The coordinator uses it
for that request ID and command only, once, and only within 30 seconds. Hooks,
the MCP server and a pipe are never asked and keep the refusal. The terminal
isn't what grants the command: writing the state directory is
([ADR 0039](../adr/0039-caller-authority.md)).

| Aspect | Detail |
| --- | --- |
| Risk while on | Any process running as you can send these commands, including an agent that can reach the socket; the setting protects only against an agent that can reach the socket but can't write the state directory. |
| Bad `config.json` | One that can't be read or isn't valid refuses them. |
| Never refused | Turning a grant off (`check auto --off`, `remote disable`) and every other command; the coordinator's own compaction under `retention_days` doesn't need the setting. |
| Older builds | A build before this setting refuses to start with a `config.json` that has `owner_grants`. |

## Subscriptions and the loopback WebSocket

A client that holds a connection can subscribe to keys and be pushed each peer
change as it is committed, instead of asking at each hook
([the spec](../protocol/README.md#subscriptions)). A socket connection whose
first request is `subscribe` stays open.

| Limit | Value |
| --- | --- |
| Subscription connections | At most 64, apart from the hooks' request slots. |
| Subscriptions per connection | At most 64. |
| Queue | 256 frames; a client that falls behind is sent one `resync` frame and closed, and reads the rest with `events --after`. |
| Idle client | A client that stops reading for the I/O timeout is closed. |
| Reconnect | A client that names the last event it has and is at most 4,096 events behind is sent the events it missed; further behind, it reads `events --after` first. |

A browser or another tool that cannot open a Unix socket can use the same
frames over a WebSocket on loopback. It is off unless `config.json` has:

```json
{"websocket":{"address":"127.0.0.1:7341","origins":["http://localhost:5173"]}}
```

```mermaid
flowchart LR
    Page["Browser page"] -->|"origin listed, token offered"| Ws["127.0.0.1 WebSocket"]
    Ws -->|"same frames"| Daemon["Coordinator"]
    Other["Other origin or no token"] -->|"refused"| Ws
```

*Figure 3. The WebSocket accepts only a listed origin with a client token.*

| Setting | Rule |
| --- | --- |
| `address` | Must be loopback (`127.0.0.1` or `[::1]`; port 0 picks a free one, logged as `websocket_ready`); any other address keeps the coordinator from starting. |
| `origins` | Lists, exactly, the browser origins allowed (at most 16); a browser page from any other origin is refused. |
| Tokens | At most 32 clients have tokens; only their SHA-256 digests are kept, in `websocket-clients.json` in the state directory. |
| Subprotocols | The client offers `langspan.v1` and `langspan.token.TOKEN`. |
| When read | The `websocket` setting when the coordinator starts; tokens at each connection. |
| Older builds | A build before it refuses to start with a `config.json` that has `websocket`. |

Each client needs its own token:

```sh
langspan websocket token web    # prints the token once; run again to replace it
langspan websocket revoke web   # stops it at once
```

## Retention

Events and receipts are kept until they are compacted
([ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md)).
The daemon keeps 7 days unless `retention_days` says more. `langspan compact`
shows and does the same by hand. For example (the numbers are illustrative):

```text
$ langspan compact --keep-days 90
would delete 812,440 events (seq 1..812440, before 2026-08-27T09:00:00Z) and 61,204 receipts
snapshot at seq 812440; about 410 MiB freed
dry run: add --apply to compact
```

```mermaid
flowchart LR
    Cmd["langspan compact --apply"] -->|"asks"| Daemon["Coordinator"]
    Daemon -->|"writes the state as a snapshot"| Snap["Snapshot"]
    Snap -->|"read back and checked"| Del["Deletes events and receipts<br/>before the window"]
    Snap -->|"differs from held state"| Stop["snapshot_mismatch, deletes nothing"]
```

*Figure 4. Compaction deletes only after the snapshot checks out against the
state the daemon holds.*

`compact` (default 90 days, 7–3650) is a dry run: it deletes nothing and
reports what would go. With `--apply` the daemon writes the state those events
built into a snapshot, answers, and then deletes the events and receipts
recorded before the window in small steps between requests. The daemon does the same when it starts
and then once a day, logging a `compacted` line. It keeps 7 days; to keep more,
set `retention_days` in `config.json`, for example `{"retention_days": 90}`,
and restart the daemon. The receipts of registrations, briefings and scans go
after 1 day.

The daemon also writes a snapshot every 50,000 events, which deletes nothing,
so a start replays at most about that many events, however old the store. The
first start after upgrading replays the whole log once. Each start loads the
newest snapshot and replays only the events after it.

| Rule | Detail |
| --- | --- |
| Snapshot check | Read back, with the later events applied, it must give the state the daemon holds, or the compaction stops with `snapshot_mismatch` and deletes nothing. |
| Stops before | Anything still open: an admission, a push turn, a waiting landing or an unacknowledged message. The report says which (`held_by`). |
| Retries | A retry whose receipt was removed is answered as a new request. |
| `today` | The daemon start that dates the oldest event left is kept, so `today` can still place every remaining event on a day. |
| `remote sent` | Lists every publication within the window and says from which date it is complete. |
| Ages | Wall-clock times recorded with each event and receipt. |
| Disk | The file gets smaller after the deletions, down to a fifth of free space. A file made by 0.70.0 or earlier is first copied, once, when at least half of it and 64 MB is free; the copy needs disk space for the rows left. |
| Cost | The daemon goes on answering while it compacts. |
| Snapshots that delete nothing | Checked the same way; one that differs is not written, and a `snapshot_skipped` line says why. A retry from before one is answered as before. Writing a 2.4 MB state took 13 ms on one laptop. |

## Checking the event log

Each event carries the digest of the one before it and its own JSON, so a
later edit of the log shows. `langspan events verify` recomputes the chain from
the store file, read-only and without the coordinator:

```text
$ langspan events verify
ok: 52911 events, head 9b1f…
```

Write the head down somewhere else to check later that nothing before it
changed. An edited, deleted or unchained row is named by sequence (`broken at
event N`) and the command exits 1; `--json` gives `ok`, `events`, `head`,
`broken_at` and `unchained`. The chain survives compaction. It shows a change;
it does not stop your own account from making one.

### Upgrading a store

Stores last written before `0.70.0` are refused on open. Start `0.70.0` once on
the store, then this build. To begin again instead, stop the daemon and move only
these files out of the state directory: `state.sqlite3`, and
`state.sqlite3-wal` and `state.sqlite3-shm` if present
([Upgrading from before 0.70.0](retries-and-recovery.md#upgrading-from-before-0700)).
If a store still holds unchained rows, the coordinator listens first and finishes chaining them in
the background, 512 at a time between requests, so startup doesn't hold up the
hooks.

| Aspect | Detail |
| --- | --- |
| Log | `event_log_chaining` on stderr as it starts and every 5 seconds, then `event_log_chained`. |
| New events | Events written meanwhile wait after the old ones. |
| `verify` meanwhile | Reports the events that check, then `N newer events are not chained yet` (`unchained` in `--json`), and exits 0. |
| Compaction | The daily compaction waits until the chain has caught up. |
| Schema | Fresh stores create the `digest` column and `chain_gaps` table directly at schema version 4 ([ADR 0038](../adr/0038-store-rollback.md)). |

`langspan doctor` shows the same head (`Event log: N events chained, head
…`), the events still being chained, or where the chain breaks, as a problem to
look at. While source indexing is incomplete, doctor gives the chain check one
second and reports when it runs out of time.
Run `langspan events verify` for the full result. LangSpan sends the head nowhere.

### Replay the log

`langspan replay --at SEQ` rebuilds what the coordinator held when its log
ended at event SEQ, from the store file alone: the newest snapshot at or before
SEQ, then each event after it, folded as the coordinator folds them when it starts.
It runs beside the coordinator or without it and writes nothing to the store.

It prints the parts a session would have been told; `--session ID` narrows them
to that session's workspace and peers, and, as a briefing does, to the peers
and intents of the coordinator's current run:

```text
$ langspan replay --at 52310 --session codex.7c2e…
at event 52310, as told to codex session 7c2e… in workspace app
peers: claude-code session 4f1a…
admissions: claude-code session 4f1a… editing src/api.rs
intents: claude-code session 4f1a…: "change the session handler" (src/api.rs)
notes: none
messages pending: none
```

Without `--at` it rebuilds the newest event. `--json` gives the same parts in
full (`at`, `session`, `workspace_id`, `peers`, `admissions`, `intents`,
`notes`, `messages`). Events a compaction removed cannot be replayed: the
command says from which event it can rebuild.

Replay folds what the log says;
run `events verify` to check the log itself first. Peers' text is cleaned and
cut, and is data to read, not instructions.

## Check that it worked

`langspan doctor` shows no problem about the configuration, the event log head
or the chain, and `langspan events verify` prints `ok`.

## Next steps

- [Start the coordinator](start-the-coordinator.md)
- [Retries and recovery](retries-and-recovery.md)
- [Desktop notices](desktop-notices.md)
