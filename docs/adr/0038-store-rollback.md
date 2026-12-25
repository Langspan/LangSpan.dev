# ADR 0038: Rolling back a build, and the compatibility policy

**Status:** Implementation decision, 27 November 2026
([issue #333](https://github.com/Langspan/LangSpan.dev/issues/333)). Amends
the rollback sentence of [ADR 0025](0025-distribution-lifecycle-and-store-beyond-the-first-release.md)'s
I5 and adds to [ADR 0015](0015-version-tolerance.md).

## Context

The usage guide said the store "stays readable by the earlier build while the
schema marker is unchanged". It isn't: the marker has been 4 since 0.2.0 while
event kinds were added, and events are read strictly (ADR 0015), so an earlier
build stops at the first event kind it doesn't know, with a parse error that
lists every kind it does know. A new build records a new kind within minutes,
so "keep the previous archive" stopped working soon after an upgrade, and
nothing told the owner what to do.

Two choices: bump the schema marker with every new kind, so every earlier
build refuses every store a later build opened; or record the newest build
that opened the store, and refuse only when the earlier build actually can't
read it.

## Decision

**The store records the newest build that opened it.** A one-row table,
`newest_writer`, holds that build's release version. Opening raises it to this
build's version and never lowers it. It is a table, not a schema change: the
marker stays 4 and builds without the table ignore it. Nothing else in the
write path changes.

**An earlier build that can read the store opens it.** Rolling back works for
as long as the later build has written nothing the earlier one can't read.

**An earlier build that can't read it refuses with one line.** When the
events or the snapshot don't read or apply and the store names a newer build, the
store doesn't open and the coordinator reports:

```text
open coordination store: this store was last written by LangSpan 0.6.0 and holds records this build (0.5.2) cannot read; start LangSpan 0.6.0 or later, or stop the daemon, move ~/.local/state/langspan/state.sqlite3 (and state.sqlite3-wal, state.sqlite3-shm if present) aside, and restart to start with an empty store (this discards coordination history)
```

Without a newer build named, the error is the existing one naming the
sequence that failed: the store is damaged, not newer. No event is appended
and nothing is reset in either case. Tests:
`s8_schema_versions_wal_synchronous_and_newer_build_refusal` in
`tests/quick/store_invariants.rs` (later versions and an event kind this build
has no variant for), and in `tests/quick/store.rs`
`the_newest_writer_is_kept_by_an_earlier_build_and_raised_by_a_later_one`.

## Compatibility policy

What a build promises to builds before and after it.

- **Clients.** The daemon answers protocol version 12 and no other (since 23
  December 2026; before, versions 3 to 10, each in its own shape). It sends
  every client the whole answer. A client of this build ignores fields it
  doesn't know in responses ([ADR 0015](0015-version-tolerance.md)).
- **The store is forward-compatible, and backward only while readable.**
  A build opens stores of its own format, `user_version`, and carries those of
  format 9 and later along (see schema markers 11 and 12 below). An earlier build opens a later
  build's store until the later build writes an event kind or field it lacks;
  from then on, a build with this ADR refuses with the line above. Releases up
  to 0.5.1 have no `newest_writer` table and can't be changed: they stop with
  `invalid persisted event at sequence N` and a list of known kinds. In both
  cases, recover by starting the later build again, or by stopping the
  coordinator and moving only these files out of the state directory:
  `state.sqlite3`, and `state.sqlite3-wal` and `state.sqlite3-shm` if present.
  That discards coordination history and starts an empty store while keeping
  `config.json`, `graph.sqlite3`, and landing state intact.
- **CLI output.** `--json` output, exit codes and the hook replies are the
  stable interface; a change to them is a breaking change in the release
  notes. Human-readable text is pinned in `tests/golden/` so every change is
  reviewed, but may change in any release.
- **`config.json`.** Every release reads it with unknown keys rejected, so a
  key written for a later build stops an earlier one from starting; remove the
  key to roll back. A key is retired by first accepting and ignoring it for at
  least one release, with a line in the release notes, and only then
  rejecting it.
- **Release notes.** A release that adds or changes the protocol
  version, an event kind or a stored field, or the schema marker says so in
  its notes, since each limits which earlier build can read what it writes.

**Amended 4 December 2026.** When the stored schema, wire version or fields,
or event kinds change, name the compatibility impact in the
release notes. A reviewer checks what the change means for older builds.
Revisit if an earlier binary refuses a store for a reason the notes omitted.

**Amended 8 December 2026 (store compatibility floor at 0.53.0 and `oldest_writer`).**
Opening an existing store now checks a minimum compatibility floor of `0.53.0`
on a plain `SQLITE_OPEN_READ_ONLY` connection (which still reads any
uncheckpointed `-wal` without checkpointing or modifying it) before any
read-write open:
- A store with `user_version < 4` (written by LangSpan `< 0.2.0`), no
  `newest_writer` table or row (written by LangSpan `< 0.6.0`), an unrecognized
  or non-text `newest_writer` value, `newest_writer < 0.53.0`, or a missing
  `events.digest` column or `chain_gaps` table (`upgrade to 0.53 did not
  finish`) is refused with one actionable line naming the writer, stating
  LangSpan `>= 0.53.0` can no longer upgrade stores written before `0.53.0`,
  and instructing the owner to stop the daemon, move only these files out of
  the state directory: `state.sqlite3`, and `state.sqlite3-wal` and
  `state.sqlite3-shm` if present (keeping `config.json`, `graph.sqlite3`, and
  landing state intact), and restart. The refused `state.sqlite3` and `state.sqlite3-wal` files are left
  byte-for-byte untouched.
- A fresh store (including an empty 0-byte `state.sqlite3`) is created directly
  at schema version 4 with all tables (including `chain_gaps`, `newest_writer`,
  and `oldest_writer`), both initial writer rows, and all indexes inside one
  transaction; the v1→v2→v3→v4 migration steps, per-open index creation, and
  in-place `digest` column migration are removed. Background chaining of
  unchained rows (`digest IS NULL`) stays because a `0.53.0`/`0.54.0` store can
  still hold unchained rows if stopped before background chaining finished.
- A one-row `oldest_writer` table is a best-effort marker recording the oldest
  `oldest_writer`-aware LangSpan version that has written to the store. Fresh
  stores record the current release version; an existing `>= 0.53.0` store
  opened without an `oldest_writer` row records `unknown, before 0.55` (never
  parseable as a release `>= 0.53.0`). Because pre-0.55 builds do not know
  about `oldest_writer`, rolling back to a pre-0.55 build can write events
  without lowering it; `oldest_writer` therefore cannot detect rollbacks on its
  own. `langspan doctor` reports both `oldest` and `newest` writer versions (or
  a not-ok finding with the same refusal reason when a store is below the
  floor). Event and snapshot replay tolerances for pre-0.53.0 shapes stay until
  older stores are past retention or refused.
- Both store refusals (below-floor and newer-build) use the same file-level
  recovery instruction: never tell the owner to move or delete the whole state
  directory. For a newer-build store, the primary guidance stays running
  LangSpan `{newer}` or later; the fallback is to stop the daemon, move only
  `state.sqlite3` (and `state.sqlite3-wal`, `state.sqlite3-shm` if present)
  aside, and restart, noting that this discards coordination history.

**Amended 23 December 2026 (floor at 0.70.0).** LangSpan has no users to
carry along yet, so a build opens only stores last written by `0.70.0` or
later. An unfinished `0.53` upgrade and a store without `oldest_writer`,
`events.digest` or `chain_gaps` can no longer occur, and their checks are
removed. Events that older releases wrote stay in an upgraded store as they
are, so a field added to an event since then stays optional.

**Amended 24 December 2026 (one format).** Nobody uses LangSpan yet, so a build
opens stores of its own format only and nothing carries an older one along:
any other `user_version` is refused untouched, naming the store file and
whether an older or a newer build wrote it. The version floor,
`oldest_writer`, the background chaining of events without a digest and the
golden stores are removed; `events.digest` is `NOT NULL`.

**Amended 24 December 2026 (an older store is set aside).** The coordinator,
holding `daemon.lock`, renames a store of an older format and its `-wal` and
`-shm` to `state.sqlite3.format-N`, or to the next free name, and starts an
empty one. `store-set-aside.json` names the place before the first rename, so
the next start finishes a move that was cut off. Nothing is deleted. A newer,
damaged or unmarked store is still refused untouched.

**Amended 8 December 2026 (state files outside the store).** Landing,
hook and ownership state lives in files beside the store, and an
earlier build can meet a field, enum variant or version a newer build wrote
there. Each file either refuses in one line naming that file, or is read
without the new data where ignoring it is safe. The refusal is:

```text
<file> was written by a newer LangSpan (`<name>` is unknown to this build); upgrade, or move <file> aside
```

It never names the state directory. Paths are relative to the state
directory, except the repository files. A file a person
edits by hand keeps its parse error and adds "; if a newer LangSpan wrote it,
upgrade, or move FILE aside", since an unknown key there may be a typo;
`config.json` names all the keys to remove instead. A repository file is read from
Git at a revision, where moving it aside does nothing, so its advice is
"upgrade, or change it at REVISION" (the revision advice), and its version
refusal is "FILE at REVISION was written by a newer LangSpan (…); upgrade, or
change it at REVISION". `.langspan/land.json` keeps the state-file advice when
`langspan setup` reads it from the working copy.

| File | New field | New variant or version |
| --- | --- | --- |
| `promote-repair/…`, `promote-follow/…` | Not read since promotion was removed | Same |
| `land-batch/WORKSPACE/*.json`, `done/*.json` | Ignored; inside `process`, skipped with the line and kept | None to meet |
| `land-queue/*.json` | Not read since held landings were removed; the files are left alone | Same |
| `land-gate-WORKSPACE.log` failure record | Ignored | None to meet |
| `land-gate-base/BASE.json` | Not read, with one warning line naming the file; the base is asked again | Same |
| `land-submissions/WORKSPACE/KEY/receipt.json` | A new top-level field is ignored; a new field in its `Command` is refused | Refused, including a new command |
| `.langspan/promotion.json` (repository) | Hand-edited: "`.langspan/promotion.json` at REVISION is not valid: …", with the revision advice added | Same |
| `.langspan/quarantine.json` (repository) | Hand-edited: the parse error, with the revision advice added | Names the version and revision, with the revision advice added |
| `spool/ID.json` | Removed unsent (ADR 0014) | Removed unsent |
| `journal/…` entries | Ignored; inside a file version, skipped with a warning; `commit --mine` names the unattributed lines | Same |
| `shell/…` run records and edit marks, `shell-changes/…` notes | Ignored; inside a file version, skipped with a warning | Same |
| `review/REPO.json` | Refused | Refused |
| `swarm/ID/launch.json`, `swarm/panes/KEY` | Refused | None to meet |
| `swarm/calls/ID` | Ignored | Refused |
| `swarm/choice.json` | Ignored | None to meet |
| `rename-continuations/…`, `rename-receipts/…`, `waited-refused/…`, `setup-connections/…` | Skipped | Skipped |
| `config.json` | Refused, naming the key to remove | None to meet |
| `.langspan/land.json` (repository) | Hand-edited: the parse error, with the revision advice added | Refused, naming the revision |

On 23 December 2026 `langspan dispatch` was removed. No build after 0.70.0
reads `dispatch/`, `worker-commit-policy.json`, `issue-areas.json`,
`.langspan/wsjf.json` or `.langspan/work-mix.json`; a file left there changes
nothing. An earlier build still reads its own. The same holds for
`watchers/`, which the between-steps watcher wrote until that day, and for
`websocket-clients.json`, whose loopback WebSocket was removed that day too.

"Ignored" fields are dropped if this build rewrites the file. These files
hold progress and evidence that this build acts on only through fields it
knows. A newer build that needs an earlier one to honor a new field adds a
variant or a version instead, which the earlier build refuses or skips.
"Skipped" and "removed unsent" files are hook and
ownership records that must not stop an agent's tool call: a skipped journal
entry leaves its lines unattributed and a skipped shell record leaves the
run's changes uncontested, the same as a lost report. Each skip writes one
warning line naming the file and the unknown name, and `commit --mine` lists
the files, with the session that wrote them, whose lines it counted as no
session's because their entry was skipped. A spool entry is
owed for at most an hour. A skipped rename continuation or receipt, wait
refusal, issue-area list or setup receipt makes the hook say less or ask
again, never act on what it can't read.

The five rows in `src/checks/landing/` were changed by owner decision while
that code is otherwise frozen, in their refusal text only: the receipt goes
through `text::newer_record`, as the dispatch files did; the two repository
files through `text::or_newer`, as `land.json` does; the proof record names
a key this build doesn't write before it compares the rest; and the base
result logs its warning through `text::log_line`.

## Consequences

- Rolling back is safe to try: the earlier build either opens the store or
  says which build to start instead.
- The refusal covers events and the snapshot. A receipt an earlier build
  can't read is still skipped (ADR 0015).
- A build with no release version (not `X.Y.Z`) never records itself.
- Releases up to 0.5.1 still fail with a parse error on a newer store; the
  usage guide says so.

**Amended 24 December 2026 (schema marker 5).** This build sets the marker to 5
when it opens a store, before it writes anything else there. A build before it
does not know the event `messages_read` ([ADR 0009](0009-agent-messages-and-handoff.md))
and stops at the marker: `unsupported SQLite schema version 5; expected at most
4`. It has read and written nothing by then. To go back, put back a copy of the
store made before the update.

**Amended 25 December 2026 (schema marker 11).** The events of markers 9 and 10 can all be
read but give another state now, so the coordinator carries such a store along: in one
transaction it checks the chain, drops the snapshots that deleted nothing, works out the
state again from the events and sets the marker. A store whose events or kept snapshot do
not fit is left as it is and set aside, like one of marker 8 or older. The marker also stops
the program before it. Its MCP server or a hook of a second installation
may still start its daemon when no daemon runs; at marker 11 that daemon stops before it reads
or writes anything, so two builds never take turns on one store. For this
reason `tests/quick/versions_in_docs.rs` refuses a new wire protocol with a marker that a release had.

**Amended 25 December 2026 (schema marker 12).** The program after 0.72.0 writes `lease_kept`,
an event 0.72.0 does not know. At marker 11 it would read such a store until it met one; at
marker 12 it stops at once and names the store file. A stored scan may now name a file by
Git's blob ID alone, without a digest, which 0.72.0 cannot read either. A store of marker 9, 10 or 11 is carried
along as above. Every open lease ends at that start, also when it is an ordinary update without
a reboot: the lease was given by another program, and an agent only asks once more.
