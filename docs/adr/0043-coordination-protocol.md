# ADR 0043: The LangSpan coordination protocol, version 1

**Status:** Accepted direction. On 28 November 2026 the owner decided that
LangSpan aims to be the standard protocol for coordinating coding agents
([epic #626](https://github.com/Langspan/LangSpan.dev/issues/626)). The design
details in this record are open for review. Written 28 November 2026 for
[issue #627](https://github.com/Langspan/LangSpan.dev/issues/627). Nothing in it
is built. It builds on the wire protocol of
[ADR 0037](0037-protocol-capabilities.md), region admission
([ADR 0012](0012-region-admission.md)) and stale reads
([ADR 0005](0005-source-versions-and-stale-writes.md),
[ADR 0022](0022-a-conflicted-file-is-refused-once.md)). It changes the decision
on row J9 of [ADR 0025](0025-distribution-lifecycle-and-store-beyond-the-first-release.md)
(see [the audit log](#the-audit-log)).

**Amended 4 December 2026.** Parts of protocol 1 have shipped. The released slices
include the envelope, scenario vectors, conformance command, opt-in loopback
WebSocket, chain verification and event replay. Each remaining migration needs
evidence of its own. Revisit when a conforming client and coordinator disagree on
a vector or a new transport changes the trust boundary.
[Protocol and conformance](../feature-map.md#protocol-and-conformance)
[Event log](../feature-map.md#event-log)

## Context

LangSpan already speaks a protocol. It is the reference implementation's
private one:

- The daemon listens on an owner-only Unix socket. Each connection carries
  one newline-terminated JSON request of at most 64 KiB and one answer
  (`src/protocol.rs`, `MAX_FRAME_BYTES`).
- Wire version 10 is current. Versions 3 to 10 are frozen shapes, and a new
  field adds a named capability, not a version (ADR 0037). Golden vectors in
  `fixtures/*-vN.json` and `fixtures/capabilities/` pin the shapes.
- The pure core decides and replays. `langspan_core::decide(state, command,
  request_id, now_ms)` returns the events and the outcome without changing
  state. `apply(state, event)` folds one event into the state. The caller
  injects time and identifiers. The store has one writer and persists the
  events before they are applied.
- Admission holds files, symbols or line ranges (ADR 0012). A symbol region
  carries a key (its name below the names that enclose it) and the digest of
  its text. The digest is recorded and not used in a decision.
- A stale base is decided per file. If the file changed since the session's
  recorded version, the whole set is refused once (ADR 0005). Two sessions
  that edit different functions of one file still each re-read after the
  other's write (ADR 0012, "After one region edit completes").
- A session learns of peer work only when a hook runs or it asks.

The protocol stays private for three reasons. No document says what a
compatible coordinator must do. The conflict rules are code in
`crates/langspan-core/src/admission.rs`, not data that another
implementation can share. A tool that is not one of our hook adapters has no
supported way to take part. To become the standard, the protocol needs a
specification that someone outside the project can implement and check.

The rules this has to meet:

- Enforcement fails closed where it guards the default branch.
- No model judgment in a decision.
- Nothing leaves the machine unless the owner turns it on.
- No network listener unless the owner turns it on, and then on loopback
  only.
- The coordinator never needs source text.
- Existing clients and stored records keep working.

## Decision

### Scope

Protocol version 1 is the contract between a **coordinator** (the daemon, or
an embedded engine) and its **clients** (hooks, the CLI, the MCP adapter, a
TypeScript client, an editor). It covers the following:

| Area | In protocol 1 |
| --- | --- |
| Framing and the handshake | Newline-terminated JSON frames of at most 64 KiB; `version` and `capabilities` as in ADR 0037. |
| Sessions | Registration, identity and liveness. Liveness never extends or releases a lease. |
| The unit | [Versioned keys](#the-unit-versioned-keys-with-typed-changes) for symbols, line regions and files, with a base and a change kind. |
| Admission | All-or-none admission of a set of keys, leases, release and expiry, refusals with a stable code. |
| Conflict rules | The [composition table](#the-conflict-table), as data. |
| Change reports | A client's report of a completed write, with the resulting hashes and kinds. |
| Delivery | Event pages (`events --after SEQ`) and [subscriptions](#transport). |
| The log | The ordered, [hash-chained](#the-audit-log) event log and replay. |

Everything else the daemon does stays a feature of the reference
implementation, outside the core protocol. It keeps its own capabilities:
briefings and their rendering, messages, notes, checks and landing, the source
index and interface notices, remote awareness through Git
([ADR 0006](0006-remote-awareness-through-git-refs.md),
[ADR 0041](0041-cross-machine-messages.md)), the dashboard and reports. A
coordinator can conform to protocol 1 without them.

### Transport

**Keep the socket and the hooks.** The transport stays the owner-only local
Unix socket: mode `0600` in a `0700` state directory, and the daemon checks
the peer's user. Every request still works one per connection, so a hook, a
shell script or a host that cannot hold a connection takes part as it does
today. Hook-only hosts keep learning at the next hook.

**Add subscriptions.** A new command, `subscribe`, keeps its connection open
after the answer. The command names a session, a set of key patterns (an
exact key, every key below a symbol key, or every key of a file) and
optionally dependents through the source index, at most 2 edges deep. It
also names `after_seq`, the last event the client has. The coordinator then
writes one frame per committed event that touches a subscribed key, in log
order, each with its `seq` and chain digest.

The delivery rules:

- **After the commit, never inside it.** A frame goes out only after its
  event is stored. The fan-out reads committed events off the writer's
  thread, so a slow subscriber never delays a decision.
- **At least once, in order, resumable.** A client that reconnects with
  `after_seq` receives every matching event it missed. A client ignores a
  `seq` it already has. The daemon refuses an `after_seq` it cannot follow
  without a gap: one past its newest event, one whose later events a
  compaction removed, and one more than 4,096 events behind, since every
  subscriber waits while the fan-out reads that far back. That client reads
  the gap through `events --after` first.
- **Bounded.** A connection that subscribed is held open and carries at
  most 64 subscriptions, with one queue of at most 256 frames. The daemon
  holds at most 64 such connections, apart from the request slots the hooks
  use, so subscribers never crowd out a hook. When a queue fills, the daemon
  writes one `resync` frame with the last `seq` it sent and closes the
  connection. The client then reads the gap through `events --after`. Every
  write to a subscriber has the daemon's I/O timeout. A subscriber that
  misses it is closed without a `resync`, because part of a frame may
  already be written; it resumes from the last `seq` it read, as after a
  restart.
- **Not presence.** An open subscription is not liveness. It neither extends
  nor releases a lease.
- **Latency.** **Target:** a frame leaves the daemon within 50 ms of the
  commit on the same machine. Nothing measured yet.

A push reaches the client process, not the model. A host puts the update in
front of the model at its own next point: a hook, an MCP result, or an
embedding that injects context. The briefing's existing per-session record of
what a session was told
([ADR 0037](0037-protocol-capabilities.md), `briefing_memory`) stays the one
place that decides what a session still needs to hear.

**One transport design, two listeners.** The owner decided on 28 November
2026 that protocol 1 serves the same transport over the Unix socket, always
on, and an **opt-in loopback WebSocket**
([#653](https://github.com/Langspan/LangSpan.dev/issues/653)), so a browser
or another tool can connect without a bridge. Both were built together in
[#628](https://github.com/Langspan/LangSpan.dev/issues/628). The WebSocket
meets these conditions:

- It is off by default. Only the owner turns it on, with `websocket` in
  `config.json`.
- It listens on loopback only. The daemon refuses to start with any other
  address.
- Each client has its own token, issued by `langspan websocket token NAME`
  and kept only as a SHA-256 digest in an owner-only file in the state
  directory. A browser cannot set a header on a WebSocket, so the client
  offers the token as a second subprotocol, `langspan.token.TOKEN`, beside
  `langspan.v1`. A connection without a valid token is refused. The file is
  read again at each handshake, so a revoked token stops at once.
- The coordinator checks that `Host` names the address the client connected
  to and that an `Origin`, when sent, is one the owner listed. It refuses
  anything else before it reads a frame, so DNS rebinding cannot reach it.
  A client that is not a browser sends no `Origin` and still needs a token.
- It carries the same frames, ordering and resume rules as the socket. It
  adds no command and grants nothing the socket does not. Each text message
  is one frame. A WebSocket connection is held, like a socket connection
  that subscribed, and carries requests as well as subscriptions.
- The threat model has a STRIDE section for it, and the conformance vectors
  ([#631](https://github.com/Langspan/LangSpan.dev/issues/631)) run over
  both transports.

The WebSocket framing is written in the daemon, on the standard library and
the existing `tokio` and SHA-1 code, with no new dependency.

### The unit: versioned keys with typed changes

**Keys.** Every coordinated thing is a key. On the wire a key is a
structured value, never a string to split:

| Key | Fields | Display form |
| --- | --- | --- |
| Symbol | `path`, `symbol` (1 to 8 names, outermost first, as in ADR 0012) | `code:src/store.rs::Store::open` |
| Line region | `path`, `start_line`, `end_line`, `file_hash` | `lines:docs/notes.txt:12-30` |
| File | `path` | `file:src/store.rs` |

A path is the path below the workspace root as the filesystem resolves it
(ADR 0005, "One file, one key"). A file key encloses every symbol and line
region of that file. A symbol key encloses the keys below it. The bounds of
ADR 0012 stay: at most 64 keys per request, names of 1 to 128 bytes without
control characters, lines 1 to 2,000,000.

**Versions.** The coordinator keeps, for each key it has seen, a **version**
and a **hash**:

- The version is the `seq` of the event that last recorded a change to the
  key. Only the coordinator assigns it, so it orders changes without
  comparing clocks.
- The hash is reported by the client. For a symbol, it is SHA-256 of the
  definition's exact bytes, from the first byte of its first line through
  its last line's terminator (or the end of the file), with nothing trimmed
  or normalized. ADR 0012's digest removes trailing whitespace, so it hides
  a change inside a multiline string literal; it stays a recorded
  description and never decides admission. For a file, it is SHA-256 of the
  bytes, or `missing`.
- A line region has no version or hash of its own. Line numbers mean
  nothing in another version of the file, so a line region is current only
  while the file is: it is decided per file as today (ADR 0005), its
  `file_hash` only locates its lines, and its kind is always `replace`. A
  new `file_hash` therefore never makes a key the coordinator has no record
  of, and a file that changed after the session's base stays stale.
- A write records a change only for the keys it names. A write to
  `Store::close` records none for `Store` or for `file:src/store.rs`.

**A write's base and what is on disk.** A write names, for each key, two
hashes and a **change kind**:

- `base_version` and `base_hash`: the version the session's write was made
  from, as the session last read or wrote it.
- `observed_hash`: the key's hash on disk at the moment the client asks,
  computed by the client from the file as it is then. This is ADR 0005's
  "version on disk", kept separate from the session's known version, so an
  unreported change stays detectable.

The change kinds:

| Kind | Meaning |
| --- | --- |
| `body_edit` | The definition's text changes; its name and signature stay. |
| `signature_change` | Its signature changes; the name stays. |
| `rename` | Its name changes; the signature stays. The write names the new key. |
| `add` | A key that did not exist at the base comes into being. |
| `remove` | The key stops existing. |
| `replace` | A whole-file write, or a line region; there is no finer kind. |

The client works out the kind on its own machine. It parses the file before
and after the edit, applied in memory, as the hook already does to place a
`MultiEdit` (ADR 0012). When it cannot tell, it sends `replace` for the file.
That choice can only hold more, never less.

**Staleness per key.** For each written symbol or file key the coordinator
first compares `observed_hash` with the hash it last recorded, then
`base_hash` with `observed_hash`, in this order:

1. The coordinator has no record of the key. The base is unknown. The key is
   admitted and listed under `base_unknown`, as for a file today (ADR 0005),
   and `observed_hash` becomes its recorded hash.
2. `observed_hash` differs from the recorded hash. A shell command, an editor
   or a checkout changed the key outside any reported write. That is a
   conflict, refused once as "changed outside any reported edit" (ADR 0005),
   whatever `base_hash` says. The refusal records `observed_hash` as the
   key's hash, as a `replace` with no session as its author, and as the
   refused session's known base for the key. That session's next write of
   the key is decided from that base, so the same change is refused once.
   Every refusal records such a base, at the version clock after it, so it
   also covers an enclosing key's change and a hash refreshed at its
   version.
3. `observed_hash` equals the recorded hash, so does `base_hash`, and no
   change is recorded after `base_version` for a key that encloses this one.
   The key is current, whatever else changed in the file.
4. Otherwise (`observed_hash` equals the recorded hash, and `base_hash`
   differs or an enclosing key changed after `base_version`), the
   [conflict table](#the-conflict-table) decides, given each change recorded
   for the key, or for a key that encloses or is enclosed by it, after
   `base_version`. A peer's `signature_change` to a class whose method's
   bytes did not change is an `encloses` change, so a write to the method
   conflicts.

A client that cannot hash the key on disk does not send the
`versioned_keys` fields for it, and the key is decided per file as today.

This removes the refusal that follows every peer write to another function of
the same file. It needs no global lock. The coordinator's one writer orders
the decisions, and no client holds anything while it waits. The refuse-once
rule of ADR 0005 and ADR 0022 stays for a conflict. A refusal records the
current hash as the session's known base, so a session that cannot report
reads (Codex) is not refused for ever.

**As built in the core ([#629](https://github.com/Langspan/LangSpan.dev/issues/629)).**
Where this section is silent, the reference takes the cautious choice:

- A version is a counter the core keeps in its state and assigns in order,
  not the store's `seq`, because `decide` and `apply` never see `seq`. It
  orders changes in the same way and replays alike.
- A change report is its own command, `report_keys`. It records each changed
  key at the next version and refreshes, without a new version, the hash of
  each enclosing key the coordinator already knows. So a later write against
  an enclosing key with the old hash is stale and names the reporter, not
  "changed outside any reported edit".
- A rename is decided against its new name too. A new name the coordinator
  knows to exist, or that changed after the base, is stale. The lease holds
  the new name beside the old one's region, so a peer cannot edit a
  definition under the name it is about to take. A rename stays in its file.
  A reported rename records the old key as `missing` and the new one as an
  `add`.
- Step 4 is decided by [the conflict table](#the-conflict-table), as built
  for #630 below.
- Line regions keep ADR 0012 and ADR 0005 unchanged. Only symbol and file
  keys carry versions.

**Compatibility.** A request without the new fields is decided as today: file
versions under ADR 0005, regions under ADR 0012. Only a client that names the
`versioned_keys` capability sends a per-key base and a kind.

### The conflict table

The rules for a stale key are data: one table that the coordinator loads at
start. The table has one cell for each combination of these three values:

- the **relation** between the written key and the changed key: `same`,
  `encloses` (the changed key encloses the written one), `enclosed` (the
  written key encloses the changed one) or `disjoint`;
- the **recorded change**'s kind;
- the **stale write**'s kind.

Each cell holds one of three results:

- `commute`: the write is admitted. The answer lists what it was rebased
  over: each key, its versions from and to, the kind and the session.
- `rekey`: a rename moved the key. The write's key is replaced by the new
  key. When the write's base hash is the one the rename started from, its
  base becomes the rename's result. Then the write is decided again against
  the new key's later changes, through at most 8 renames.
- `conflict`: the write is refused with `stale_base`. The refusal carries the
  other side's change kind, session and intent.

The loader refuses a table with a gap (a missing cell) or a contradiction (a
cell given twice, or `rekey` where the recorded change is not a `rename`).
The coordinator does not start with a refused table. It never falls back to
an unchecked rule. The table's SHA-256 is recorded with the `booted` event
that starts each daemon generation, so a replay knows which rules decided it.

The first table chooses conflict wherever the composition is not known to be
safe. The cells for the `same` relation:

| Recorded change \ stale write | `body_edit` | `signature_change` | `rename` | `add` | `remove` | `replace` |
| --- | --- | --- | --- | --- | --- | --- |
| `body_edit` | conflict | conflict | conflict | conflict | conflict | conflict |
| `signature_change` | conflict | conflict | conflict | conflict | conflict | conflict |
| `rename` | rekey | conflict | conflict | conflict | conflict | conflict |
| `add` | conflict | conflict | conflict | conflict | conflict | conflict |
| `remove` | conflict | conflict | conflict | conflict | commute | conflict |
| `replace` | conflict | conflict | conflict | conflict | conflict | conflict |

The other relations follow these rules:

- `disjoint`: every cell is `commute`. A change to `Store::close` does not
  make a write to `Store::open` stale.
- `encloses`: `rekey` when the recorded change is a `rename` (renaming `Store`
  moves `Store::open` to `NewStore::open`). Otherwise the cell is `conflict`.
- `enclosed`: `conflict`. The written key's text contains the changed one.

The cells are deliberately cautious. A `body_edit` over a peer's `body_edit`
of the same symbol conflicts because the coordinator never sees text and
cannot merge it. A `body_edit` over a peer's `signature_change` conflicts
because the body may use the old parameters. A cell moves from `conflict` to
`commute` only with a test and evidence that the two changes compose. That
change edits the table file and this ADR.

Concurrent leases keep the overlap rule of ADR 0012 unchanged. Two active
leases on one path are separate only when both were located and every pair of
their keys is one of these:

- two symbol keys, neither equal to nor enclosing the other;
- two line regions with the same `file_hash` whose ranges share no line.

Every other pair conflicts. That includes a file key on either side, a symbol
key with a line region, line regions with different `file_hash` values, and
line regions whose ranges intersect without either enclosing the other
(12–30 and 25–40). The reference is `separate` in
`crates/langspan-core/src/admission.rs`. The table decides only what a
**stale** write meets after the fact.

**As built ([#630](https://github.com/Langspan/LangSpan.dev/issues/630)).**
Where this section is silent, the reference takes the cautious choice:

- The table is `crates/langspan-core/conflict-table.txt`, built into the
  coordinator. A header names the six write kinds; each row gives a relation,
  a recorded kind and a cell per column. The store loads and checks it as it
  opens, and the daemon does not start when the table is refused.
- Its SHA-256 is a `conflict_table_loaded` event committed in the same
  transaction as `booted`, not a field of `booted`. A new field there would
  have changed every construction of the event in the code and its tests;
  the record and its guarantee are the same.
- The coordinator keeps a key's last change only, so the table meets the
  last recorded change of each key in the written key's file after the base.
  An earlier change that a later one hid can only make the decision
  stricter, never looser, except where a `remove` follows it, and a removal
  over a removal is safe whatever came before.
- A write commutes only when every cell commutes and at least one change is
  to a related key; otherwise nothing explains the stale base, and it is
  refused.
- A refusal names the first change, in version order, whose cell does not
  commute, another session's when there is one: a rename before the add of
  its new name, and a peer before the writer's own earlier change.
- A `rekey` cell follows the rename. The rename's new key is the `add` that
  `report_keys` records at the next version, and the decision starts again
  from that version. The changes before the rename must commute. The lease's
  `rebased_over` lists the rename, with `rekeyed` naming the new key.
- The coordinator keeps a rename's starting point: the version and hash the
  key had before it. A write of the renamed key follows the first rename only
  when its base hash is that hash; a later rename it reaches, or a key inside
  a renamed key, when its base is no older than that version (a key inside
  also follows a rename with no starting point). Otherwise, or
  past 8 renames, or when the log has no `add` after the rename, the write is
  refused and the refusal names the rename.
- The capability `composition_table` gates the new fields and the event;
  the decisions are the same for a client without it.

### Determinism and replay

The protocol's decisions are a pure function:

- `decide` receives the state, the command, the request ID and the time, and
  returns events and an outcome. It reads no clock, no randomness and no
  file.
- `apply` folds one event into the state. The state at `seq` N is the fold of
  events 1 to N, from a snapshot when there is one (J7 of ADR 0025).
- Iteration order is defined: keys and maps are ordered (`BTreeMap` in the
  reference), never hash order.
- The composition table and the protocol version are inputs, recorded in the
  log.

Two conforming coordinators that replay the same events answer every later
command alike. Given the same log, command, request ID and time, each returns
the same events and outcome. The spec defines the state only through those
answers, so an implementation can store it however it likes.
`langspan-core` is the reference. Golden scenario vectors record a command
sequence with its request IDs and times, then the expected events and
outcomes. A conformance suite replays them against any implementation
([#631](https://github.com/Langspan/LangSpan.dev/issues/631)).

The client's classification of a change kind is not part of this guarantee.
Two parser versions can classify one edit differently. The coordinator
decides deterministically from what it is told, and the spec says how a
client must classify.

### The audit log

[Issue #91](https://github.com/Langspan/LangSpan.dev/issues/91) adds the chain.
Each event row carries `digest`: SHA-256 of the previous row's digest and this
row's event JSON. `langspan events verify` names the first sequence that does
not match, and `langspan replay --at SEQ` rebuilds the state at a sequence
without writing to the store.

In the protocol, under the capability `chained_events`, an event page and a
subscription frame carry three things for each event: its `digest`, the
`prev_digest` it chains from, and the event's stored JSON exactly as hashed.
A client can then check two different things:

- **That one event belongs at its place in the chain.** It recomputes
  `digest` from `prev_digest` and the stored JSON. This works for every
  event received, filtered or not.
- **That nothing between two events is missing or changed.** This holds only
  over an unfiltered range, where each event's `prev_digest` is the digest of
  the one before it. A subscription filters by key, and ADR 0037 filters
  pages by the event types a client supports, so gaps are normal there. For
  a gap from N to M, the client reads the range through an **unfiltered
  page**: `events` after N, naming `opaque_events` as well as
  `chained_events`, returns every event up to M, types it does not support
  included, with the stored JSON it need not parse. The page is bounded by
  the frame size like any other, and the client checks the links across it.

A filtered stream therefore shows each event's integrity, not its
continuity. Where compaction removed rows, the first event after them chains
from the recorded digest of the last deleted row, its `prev_digest`, and the
check resumes from it.

*Amended 29 November 2026 (issue #631).* The unfiltered page was first an
`unfiltered: true` field on `events`. ADR 0037's `opaque_events` already
gives a client every event type on a page, so a page naming both
capabilities is the unfiltered page, and `events` keeps its two fields. An
event shown redacted (a check's output with a secret removed) is sent
without its stored JSON, so the redaction holds on the wire; its own link
cannot be checked there, the links on either side still can, and `events
verify` checks it locally.

ADR 0025 decided "not now" for row J9, because the store has one writer and
is owner-only, and a chain shows tampering without preventing it. That row
now points here. The owner's
decision of 28 November 2026 names the threat that a chain answers. A
standard needs a record that a person, or a second implementation replaying
the same log, can check after the fact. The limits of ADR 0025 still hold.
The chain detects and does not prevent. Nobody signs it. LangSpan sends the
head digest nowhere. The daemon keeps running when the chain breaks.

### Versioning

Protocol version 1 is wire version 10 plus a named set of capabilities. No
wire version 11 is needed, because each slice adds fields, and ADR 0037 gives
an addition a capability:

| Capability | Adds | Slice |
| --- | --- | --- |
| `subscriptions` | `subscribe`, its event, `resync` frames | [#628](https://github.com/Langspan/LangSpan.dev/issues/628) |
| `versioned_keys` | structured keys, `base_version`, `base_hash`, `observed_hash`, change kinds | [#629](https://github.com/Langspan/LangSpan.dev/issues/629) |
| `composition_table` | `rebased_over`, `rekeyed`, the conflicting change in `stale_base` | [#630](https://github.com/Langspan/LangSpan.dev/issues/630) |
| `chained_events` | `digest`, `prev_digest` and stored JSON on events in pages and frames | [#91](https://github.com/Langspan/LangSpan.dev/issues/91), [#631](https://github.com/Langspan/LangSpan.dev/issues/631) |

None of the four has a "since" version, so only a client that names it gets
it. Versions 3 to 10 keep their frozen shapes and vectors. The spec defines
**protocol 1** as wire version 10 with those four capabilities. A
coordinator conforms when it grants all four and passes the suite. A breaking
change, such as withdrawing a capability or redefining a field, becomes
protocol 2 and wire version 11.

The mapping is built
([#639](https://github.com/Langspan/LangSpan.dev/issues/639)): the table
above names the four, and `tests/protocol_conformance.rs` fails when it or
the spec's status table names others, or when one gains a "since" version.
`docs/protocol/vectors/versioning.json` replays a version 3 client beside a
protocol 1 client, each sent its own frame, and a client naming a capability
the coordinator lacks, answered with what it was granted.

The composition table carries its own `table_version`. A cell change that
only relaxes a conflict keeps protocol 1. The log records the table's hash,
so a replay is exact.

The opt-in loopback WebSocket
([#653](https://github.com/Langspan/LangSpan.dev/issues/653)) is part of
protocol 1, by the owner's decision of 28 November 2026; it was planned as
1.1. It is a second transport for the same frames, so it changes no wire
shape and needs no wire version. A coordinator that offers it passes the
suite over it too.

### Clients

1. **The reference clients.** The hooks, the CLI and the MCP adapter already
   build every request through `Request::new` and keep working unchanged.
2. **TypeScript first**
   ([#632](https://github.com/Langspan/LangSpan.dev/issues/632)). Most agent
   hosts and editors are written in it. It is a Node client over the Unix
   socket, plus a transport-agnostic build for a browser behind an embedder's
   bridge. It is published under the project's license, with the conformance
   suite in its CI.
3. **An embedding API.** A host links `langspan-core` and drives `decide` and
   `apply` with its own store. It must persist the events before it applies
   them, and it must have one writer. The conformance suite checks it.
4. Other languages follow on demand. Each one passes the same suite.

### Security

The trust model does not change:

- **Owner-only.** The socket and state directory belong to the owner, and the
  daemon checks the peer's user. A subscription is a longer connection by the
  same user. It grants nothing a request does not grant. Owner grants stay
  behind `"owner_grants": true` ([ADR 0039](0039-caller-authority.md)). The
  opt-in WebSocket replaces the user check with a token per client and the
  `Host` and `Origin` checks, and reaches the same operations.
- **No source text in a decision.** The coordinator decides from paths,
  symbol names, line numbers, hashes and kinds. A client parses and hashes
  on its own machine. Names and paths are metadata taken from the
  repository. They stay on the machine unless the owner turns on sharing
  (ADR 0006). Interface notices still carry signatures for briefings, under
  their existing capability; no decision reads them.
- **Repository and peer text is data.** A symbol name, an intent or a note
  that arrives in a frame is bounded, carries a label and grants nothing. A
  client that shows it to a model shows it as data.
- **Fail closed.** A table with gaps keeps the coordinator from starting. A
  write the client cannot classify is a `replace`. Landing on the default
  branch keeps its own checks ([ADR 0007](0007-check-evidence-integration-and-landing.md)).
- **Bounded.** The limits are the frame size, the keys per request, the
  subscriptions per connection, the held connections, the queue per
  connection and the I/O timeouts.

Each slice that adds or widens a boundary updates
[the threat model](../security/threat-model.md) in its own pull request:
subscriptions and the loopback WebSocket (#628, #653) and the embedding API
(#632).

### Out of scope

- Merging or rewriting source text, and any coordinator that reads it.
- Model judgment in any decision.
- A listener on any address other than loopback, a hosted service, or a
  transport across machines. Remote awareness stays on Git refs (ADR 0006,
  ADR 0041). The opt-in loopback WebSocket is the only listener.
- Filesystem fencing. Admission stays cooperative, and a write outside the
  hooks can bypass it.
- Authentication beyond the operating system's user, apart from the
  per-client token of the WebSocket, and signing the log.
- How a host shows an update to its model, and the text of briefings.
- Windows named pipes, which follow demand (ADR 0025).

## Alternatives considered

- **Use MCP as the coordination protocol.** MCP connects one host to its
  tools. It has no shared order of events, no replay and no conflict rules
  between peers, and those would still have to be specified. MCP stays an
  adapter onto this protocol.
- **Merge text at the coordinator (operational transforms or CRDTs).** That
  needs source text at the coordinator, and it merges without review. Both
  break the rules this record has to meet.
- **The socket alone in protocol 1, the WebSocket in 1.1.** A WebSocket
  widens the trust boundary to anything that can reach the port, and needs
  authentication that the socket's user check already gives, so it was first
  deferred. The owner moved it into protocol 1 on 28 November 2026 (#653),
  so a browser needs no bridge. It stays opt-in and loopback only, with a
  token per client and `Host` and `Origin` checks.
- **A WebSocket library.** A crate would bring HTTP parsing, extensions and
  fragmentation that a loopback listener of one-frame text messages does not
  need. The framing is about 150 lines on `tokio`, with the handshake parser,
  `Host` check and constant-time compare the dashboard already has.
- **A plain HTTP service.** Request and answer over HTTP cannot carry a
  subscription's push without another mechanism. The WebSocket covers both.
- **Wire version 11 for protocol 1.** ADR 0037 exists to avoid one version
  per feature. Every slice here adds fields, so capabilities carry it, and
  versions 3 to 10 lose nothing.
- **Conflict rules as code.** That is today's state, and Rust's exhaustive
  `match` already catches a missing case. But another implementation cannot
  share a `match`, and nothing checks that two implementations agree. A table
  in data is one owner of the rule for every implementation, with its gaps
  checked at load.
- **Keep the per-file stale rule.** It is simple and already shipped. But
  every peer write to any function refuses every other session's next edit
  of that file, and that cost grows with the number of agents.
- **Poll the event log faster instead of pushing.** A hook runs only at a
  tool call. Polling between tool calls costs work on every client for every
  idle interval and still arrives late.

## Consequences

- An outside implementer gets a specification, a schema, vectors and a suite
  to check a coordinator against. LangSpan becomes one implementation, the
  reference.
- Sessions that edit different functions of one file stop refusing each
  other after every write, when both clients send per-key bases. Older
  clients keep today's behavior.
- The first table refuses more than a human might, because it is cautious by
  construction. Relaxing a cell needs evidence.
- The client takes on more work: it parses before and after, hashes and
  classifies. A wrong classification can admit a write that should conflict,
  but only within one key's text. A client that is unsure sends `replace`.
- A subscriber costs the daemon a queue and a connection, both bounded.
- The log gains a digest per event, and a replay records the table it used.
- Every new frame needs a JSON Schema, golden vectors and conformance
  scenarios before it counts as part of protocol 1.

## Migration path

Each slice lands in its own pull request, behind its capability, with golden
vectors and tests. The slices:

1. **Transport, [#628](https://github.com/Langspan/LangSpan.dev/issues/628)
   and [#653](https://github.com/Langspan/LangSpan.dev/issues/653).**
   `subscribe`, its frames and limits, and the `subscriptions` capability,
   served over the owner-only socket and the opt-in loopback WebSocket
   (off by default, a token per client, `Host` and `Origin` checks), with a
   threat-model update and the conformance vectors run over both
   transports. Done when a subscribed session receives a peer's change
   without polling, in an integration test with two real sessions. Built:
   `tests/subscriptions.rs`, `tests/websocket.rs` and
   `tests/transport_conformance.rs`.
2. **The unit, [#629](https://github.com/Langspan/LangSpan.dev/issues/629).**
   Structured keys, per-key versions and hashes, the observed hash on disk,
   change kinds classified in the hook, and the `versioned_keys` capability.
   A test changes a recorded key outside any report and is refused once. A
   request without the capability is decided as today.
3. **Conflict rules, [#630](https://github.com/Langspan/LangSpan.dev/issues/630).**
   The table file, its loader with gap and contradiction checks, a test for
   every cell, and `rebased_over` and `rekeyed` in the answers. Starts after
   #629. Built: `crates/langspan-core/conflict-table.txt`,
   `crates/langspan-core/tests/conflict_table.rs`,
   `docs/protocol/vectors/conflict-table.json` and
   `docs/protocol/vectors/conflict-rekey.json`.
4. **Audit log, [#91](https://github.com/Langspan/LangSpan.dev/issues/91).**
   The chain, `events verify`, `replay --at`, and `chained_events` in pages and
   frames, with unfiltered pages. A test verifies a filtered subscription
   across a gap by reading it unfiltered. It is independent of 1 to 3.
   Built: `src/store/chain.rs` and, on the wire,
   `tests/event_log_coordinator.rs` and `tests/subscriptions.rs`
   (issue #631).
5. **Spec and conformance, [#631](https://github.com/Langspan/LangSpan.dev/issues/631).**
   The normative spec, a JSON Schema per frame, scenario vectors from
   `langspan-core`, and a suite that runs against LangSpan and any other
   coordinator. Starts after 1 to 4 have their frames. Built:
   `docs/protocol/`, `tests/protocol_conformance.rs`, and
   `langspan conformance run`, which replays the vectors against a
   coordinator behind an adapter that takes the log and each request's time
   (`tests/conformance_suite.rs`: the reference, and a second coordinator
   written from the spec).
6. **Reach, [#632](https://github.com/Langspan/LangSpan.dev/issues/632).** The
   TypeScript client and the embedding API, each with the suite in its CI.
   Starts after #631.

The WebSocket was slice 7, protocol 1.1, until the owner's decision of 28
November 2026 moved it into slice 1.

The token cost work
([#624](https://github.com/Langspan/LangSpan.dev/issues/624)) is a child of the
same epic and runs alongside, with no dependency on this order.
