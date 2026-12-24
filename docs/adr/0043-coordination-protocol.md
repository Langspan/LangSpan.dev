# ADR 0043: The LangSpan coordination protocol, version 1

**Status:** Superseded in part, 24 December 2026: the conformance suite, WCP and the WebSocket were removed. The wire protocol is described in [docs/protocol](../protocol/README.md).
Accepted direction. On 28 November 2026 the owner decided that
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
[Protocol and conformance](../feature-map.md#protocol)
[Event log](../feature-map.md#event-log)

**Amended 24 December 2026, conformance.** `langspan conformance` and its
Python coordinator are removed; `tests/protocol_conformance.rs` still replays
every vector against the reference.

**Amended 23 December 2026, transport.** The opt-in loopback WebSocket is
removed: the socket is the only transport, and LangSpan opens no TCP listener.
It was for a browser client, off by default, and both of its clients (the
dashboard page and the live view) are gone. With it went its listener, its
framing and handshake, `langspan websocket token|revoke`, the client tokens and
their file. A `config.json` that still has `websocket` loads, and `doctor` names
the key. What this record says of the WebSocket below is history.

**Amended 23 December 2026.** Versioned keys (`versioned_keys`) and the conflict
table (`composition_table`), which decided only their stale writes, are withdrawn.
No client ever sent a key: of 5,091 tool admissions in the store of the machine
LangSpan is developed on, none had `keys`, and its log has no `report_keys` and no
`keys_recorded`. A stale write is decided per file (ADR 0005) and a held one by
region (ADR 0012), as it always was in practice. The vectors, the
command, its outcome and the table file are gone. Stored `keys_recorded` and
`conflict_table_loaded` events and lease fields still load and decide nothing.
What a client would have to do is in the Git history of this record: classify each
edit and hash each definition before and after it. Bring it back only with a client
that sends it, and with evidence that refusals per file cost more than that work.

## Context

LangSpan already speaks a protocol. It is the reference implementation's
private one:

- The daemon listens on an owner-only Unix socket. Each connection carries
  one newline-terminated JSON request of at most 64 KiB and one answer
  (`src/protocol.rs`, `MAX_FRAME_BYTES`).
- Wire version 10 is the only one, and a new field adds a named capability,
  not a version (ADR 0037). Golden vectors in `fixtures/*-v10.json` pin the
  shapes.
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
an embedded engine) and its **clients** (hooks, the CLI, the MCP adapter,
an editor). It covers the following:

| Area | In protocol 1 |
| --- | --- |
| Framing and the handshake | Newline-terminated JSON frames of at most 64 KiB; `version` and `capabilities` as in ADR 0037. |
| Sessions | Registration, identity and liveness. Liveness never extends or releases a lease. |
| The unit | [Keys](#the-unit) for symbols, line regions and files. |
| Admission | All-or-none admission of a set of keys, leases, release and expiry, refusals with a stable code. |
| Conflict rules | [Concurrent leases](#concurrent-leases) of one path. |
| Change reports | A client's report of a completed write, with the resulting hashes. |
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

### The unit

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

**Withdrawn.** The rest of this section gave each key a version and a hash and
decided a stale write per key. See the amendment of 23 December 2026 above. Keys
remain as what a subscription watches.

### Concurrent leases

Concurrent leases keep the overlap rule of ADR 0012 unchanged. Two active
leases on one path are separate only when both were located and every pair of
their keys is one of these:

- two symbol keys, neither equal to nor enclosing the other;
- two line regions with the same `file_hash` whose ranges share no line.

Every other pair conflicts. That includes a file key on either side, a symbol
key with a line region, line regions with different `file_hash` values, and
line regions whose ranges intersect without either enclosing the other
(12–30 and 25–40). The reference is `separate` in
`crates/langspan-core/src/admission.rs`.

### Determinism and replay

The protocol's decisions are a pure function:

- `decide` receives the state, the command, the request ID and the time, and
  returns events and an outcome. It reads no clock, no randomness and no
  file.
- `apply` folds one event into the state. The state at `seq` N is the fold of
  events 1 to N, from a snapshot when there is one (J7 of ADR 0025).
- Iteration order is defined: keys and maps are ordered (`BTreeMap` in the
  reference), never hash order.
- The protocol version is an input, recorded in the log.

Two conforming coordinators that replay the same events answer every later
command alike. Given the same log, command, request ID and time, each returns
the same events and outcome. The spec defines the state only through those
answers, so an implementation can store it however it likes.
`langspan-core` is the reference. Golden scenario vectors record a command
sequence with its request IDs and times, then the expected events and
outcomes. A conformance suite replays them against any implementation
([#631](https://github.com/Langspan/LangSpan.dev/issues/631)).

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
| `chained_events` | `digest`, `prev_digest` and stored JSON on events in pages and frames | [#91](https://github.com/Langspan/LangSpan.dev/issues/91), [#631](https://github.com/Langspan/LangSpan.dev/issues/631) |

The spec defines
**protocol 1** as wire version 10 with those capabilities. A coordinator
conforms when it grants them all and passes the suite. A breaking change, such
as redefining a field, becomes protocol 2 and wire version 11. Withdrawing a
capability does not: a client that names it is not granted it (ADR 0037).

The mapping is built
([#639](https://github.com/Langspan/LangSpan.dev/issues/639)): the table
above names them, and `tests/protocol_conformance.rs` fails when it or
the spec's status table names others.

The opt-in loopback WebSocket
([#653](https://github.com/Langspan/LangSpan.dev/issues/653)) is part of
protocol 1, by the owner's decision of 28 November 2026; it was planned as
1.1. It is a second transport for the same frames, so it changes no wire
shape and needs no wire version. A coordinator that offers it passes the
suite over it too.

### Clients

1. **The reference clients.** The hooks, the CLI and the MCP adapter already
   build every request through `Request::new` and keep working unchanged.
2. **An embedding API.** A host links `langspan-core` and drives `decide` and
   `apply` with its own store. It must persist the events before it applies
   them, and it must have one writer. The conformance suite checks it.
3. Other languages follow on demand. Each one passes the same suite.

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
- **Fail closed.** Landing on the default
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
  per feature. Every slice here adds fields, so capabilities carry it.
- **Poll the event log faster instead of pushing.** A hook runs only at a
  tool call. Polling between tool calls costs work on every client for every
  idle interval and still arrives late.

## Consequences

- An outside implementer gets a specification, a schema, vectors and a suite
  to check a coordinator against. LangSpan becomes one implementation, the
  reference.
- A subscriber costs the daemon a queue and a connection, both bounded.
- The log gains a digest per event.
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
   `tests/coordinator/subscriptions.rs`, `tests/quick/websocket.rs` and
   `tests/coordinator/transport_conformance.rs`.
2. **The unit, [#629](https://github.com/Langspan/LangSpan.dev/issues/629).**
   Per-key versions and hashes. Built in the coordinator, never sent by a
   client, withdrawn on 23 December 2026.
3. **Conflict rules, [#630](https://github.com/Langspan/LangSpan.dev/issues/630).**
   The table for stale keys. Built, and withdrawn with them.
4. **Audit log, [#91](https://github.com/Langspan/LangSpan.dev/issues/91).**
   The chain, `events verify`, `replay --at`, and `chained_events` in pages and
   frames, with unfiltered pages. A test verifies a filtered subscription
   across a gap by reading it unfiltered. It is independent of 1 to 3.
   Built: `src/store/chain.rs` and, on the wire,
   `tests/coordinator/event_log_coordinator.rs` and `tests/coordinator/subscriptions.rs`
   (issue #631).
5. **Spec and conformance, [#631](https://github.com/Langspan/LangSpan.dev/issues/631).**
   The normative spec, a JSON Schema per frame, scenario vectors from
   `langspan-core`, and a suite that runs against LangSpan and any other
   coordinator. Starts after 1 to 4 have their frames. Built:
   `docs/protocol/`, `tests/protocol_conformance.rs`, and
   `langspan conformance run`, which replays the vectors against a
   coordinator behind an adapter that takes the log and each request's time
   (`tests/coordinator/conformance_suite.rs`: the reference, and a second coordinator
   written from the spec).
6. **Reach, [#632](https://github.com/Langspan/LangSpan.dev/issues/632).** The
   embedding API, with the suite in its CI.
   Starts after #631.

The WebSocket was slice 7, protocol 1.1, until the owner's decision of 28
November 2026 moved it into slice 1.

The token cost work
([#624](https://github.com/Langspan/LangSpan.dev/issues/624)) is a child of the
same epic and runs alongside, with no dependency on this order.
