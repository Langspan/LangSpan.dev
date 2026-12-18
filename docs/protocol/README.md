# LangSpan coordination protocol, version 1

This document specifies the contract between a LangSpan **coordinator** and
its **clients**. A coordinator is the LangSpan daemon or any other program
that decides admissions for a coordination domain. A client is a hook, the
command line, the MCP adapter, an editor or any other program that sends it
requests. [ADR 0043](../adr/0043-coordination-protocol.md) records the
decisions behind this document; where the two disagree, the ADR wins and this
document is a bug. [Embedding the protocol](embedding.md) covers the
TypeScript client and linking the reference engine.

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT", "SHOULD",
"SHOULD NOT", "RECOMMENDED", "NOT RECOMMENDED", "MAY" and "OPTIONAL" in this
document are to be interpreted as described in BCP 14
([RFC 2119](https://www.rfc-editor.org/rfc/rfc2119) and
[RFC 8174](https://www.rfc-editor.org/rfc/rfc8174)) when, and only when, they
appear in all capitals, as shown here.

## Status

Protocol 1 is wire version 10 plus four capabilities (ADR 0043,
"Versioning"). The reference coordinator answers wire version 10 today and
grants all four:

| Capability | Status | What it adds | Slice |
| --- | --- | --- | --- |
| `subscriptions` | Built, over the socket and the opt-in WebSocket | [`subscribe`](#subscriptions), its `subscribed` and `event` frames, `resync` frames | [#628](https://github.com/Langspan/LangSpan.dev/issues/628), [#653](https://github.com/Langspan/LangSpan.dev/issues/653) |
| `versioned_keys` | Built in the coordinator; no hook sends it yet | Structured keys, `base_version`, `base_hash`, `observed_hash`, change kinds; [`report_keys`](#report_keys) | [#629](https://github.com/Langspan/LangSpan.dev/issues/629) |
| `composition_table` | Built in the coordinator | [The conflict table](#the-conflict-table): a lease's `rebased_over` and its `rekeyed`, the conflicting change in `stale_base`, `conflict_table_loaded` | [#630](https://github.com/Langspan/LangSpan.dev/issues/630) |
| `chained_events` | Built, on event pages and subscription frames | [The chain](#the-chain): `digest`, `prev_digest` and `stored` on each event | [#91](https://github.com/Langspan/LangSpan.dev/issues/91), [#631](https://github.com/Langspan/LangSpan.dev/issues/631) |

This document specifies every frame of protocol 1, with schemas and, for the
request and answer frames, scenario vectors. A coordinator conforms to
protocol 1 when it grants all four capabilities and passes the scenario
vectors. The reference coordinator conforms: [the conformance
suite](#conformance-suite) passes every vector against it.

The suite in `tests/protocol_conformance.rs` replays the vectors against the
reference coordinator's decision core, so this document cannot drift from the
code without a failing test. That test also fails when the reference
coordinator gains one of the four capabilities while this table still says
"Not built".

## Scope

Protocol 1 covers framing and the version handshake, workspaces and
sessions, process liveness, all-or-none admission of files and regions,
leases with completion and expiry, stale bases, reports of a completed tool
call and of a file version a session read or wrote, and the event log with
its pages.

The reference coordinator also answers many other commands: briefings,
messages, notes, checks and landing, turns, the source index, remote
awareness and reports. Those stay features of the reference implementation,
outside protocol 1. A coordinator MAY implement them. A protocol 1 client
MUST NOT depend on them.

## Transport

The transport is a Unix domain stream socket, and, when the owner turns it
on, a WebSocket on loopback. Both carry the same frames.

- The coordinator MUST create the socket with mode `0600` inside a directory
  of mode `0700`, both owned by the user it runs as.
- The coordinator MUST refuse a connection whose peer runs as another user.
- The coordinator MUST NOT listen on a network address other than the
  WebSocket below.
- A socket connection carries exactly one request and one response, unless
  its request is [`subscribe`](#subscriptions). The client writes one
  request frame. The coordinator writes one response frame and closes the
  connection.

**The WebSocket** (RFC 6455) is for a browser or another tool that cannot
open a Unix socket. It adds no command and grants nothing the socket does
not.

- A coordinator MUST NOT listen on it unless its owner configured it, and
  MUST NOT listen on any address that is not loopback (`127.0.0.0/8` or
  `::1`). The reference refuses to start with such an address.
- A client offers the subprotocols `langspan.v1` and `langspan.token.TOKEN`,
  where `TOKEN` is a client token the owner issued. The coordinator answers
  `langspan.v1`.
- The coordinator MUST refuse the handshake, before it reads any frame,
  when the `Host` header does not name the address the client connected to
  (or `localhost` with that port), when an `Origin` header is not one the
  owner listed, or when the token is missing, unknown or revoked. The
  reference answers 421, 403 and 401.
- Each text message is one frame, without the newline. A client MUST mask
  its frames and MUST NOT fragment them; a message is at most 65,536 bytes.
  The coordinator answers pings and closes on any other frame.
- A WebSocket connection is held: it carries any number of requests, each
  answered in order, and the frames of its subscriptions.

A frame is one JSON object (RFC 8259) encoded as UTF-8 and followed by one
newline byte (`0x0A`). A frame is at most 65,536 bytes including that newline.

- A client MUST NOT send a frame of more than 65,536 bytes.
- A coordinator MUST answer `invalid_frame` to a request that has more than
  65,536 bytes before its first newline, or that ends without a newline.
- A coordinator MUST answer `read_timeout` when the request frame does not
  arrive within its I/O timeout. The reference coordinator's I/O timeout is
  configurable from 100 to 5,000 milliseconds, with 2,000 as the default.
- A coordinator MUST NOT write a response frame of more than 65,536 bytes. It
  cuts an answer to fit, as each outcome below describes.

## Requests

A request frame is an object with these fields
([`schema/request.schema.json`](schema/request.schema.json)):

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | integer, REQUIRED | The wire version the client speaks, from 3 to 10. Protocol 1 clients MUST send 10. |
| `request_id` | string, REQUIRED | 1 to 128 ASCII letters, digits, `.`, `_` or `-`. Identifies the request for an identical retry. |
| `command` | object, REQUIRED | The operation. Its `op` field names it; [Commands](#commands) lists each. |
| `capabilities` | array of strings, OPTIONAL | The capabilities the client reads (ADR 0037). |

The coordinator MUST refuse a request with a field that its version does not
define, or a command with a field that its `op` does not define, with
`invalid_request`. It MUST answer `unsupported_version` to a `version`
outside the range it answers.

**Capabilities.** When a request names `capabilities`, the coordinator grants
the named capabilities it knows and ignores the names it does not know. When
a request names none, the coordinator grants the capabilities of the
request's version (ADR 0037). A coordinator MUST NOT send a field that a
capability gates to a client it did not grant that capability. When a request
names a capability the coordinator does not know, the response MUST carry
`capabilities`, the names it granted.

**Versioning.** Protocol 1 adds no wire version: it is wire version 10 with
the four capabilities of [Status](#status) (ADR 0043, "Versioning"), and a
protocol 1 client names all four. None of them reaches a client that does
not name it, so a client of versions 3 to 10 that names none is answered in
its own version's shape and is never sent a protocol 1 field or event. It
still shares admission with protocol 1 clients: a keyed lease holds its
whole-file edit, and a key it changed without reporting is refused once to
the next keyed writer as changed outside any report. A coordinator that
does not know one of the four answers with `capabilities`, as for any name
it does not know. The client MUST treat each capability left out of that
list as not granted, and use the wire version 10 form of what it gates,
such as an `admit_tool` without `keys`. A breaking change becomes protocol
2 and wire version 11.

**Retries.** A request ID identifies one operation. A client that retries an
operation MUST send the same command under the same request ID. The
coordinator MUST answer an identical retry of a command it recorded with the
recorded outcome and `replayed: true`, without deciding it again. It MUST
refuse a different command under a recorded request ID with
`request_id_conflict`. Reads are never recorded, so a read is answered
afresh.

## Responses

A response frame is an object with these fields
([`schema/response.schema.json`](schema/response.schema.json)):

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | integer | The request's version when the coordinator answers it; otherwise the coordinator's own. |
| `request_id` | string | The request's ID, or `""` when the request could not be read. |
| `replayed` | boolean | `true` when the outcome is a recorded one, answered again for an identical retry. |
| `generation` | integer | The coordinator's current generation. `0` when the request was refused before the coordinator's state was read. |
| `lease_valid` | boolean or `null` | For an outcome that names a lease (`admitted`, `completed`, an `observed` naming one), whether that lease is active, of the current generation and unexpired at the time of the answer. Otherwise `null`. |
| `outcome` | object | What happened. Its `type` field names it. |
| `capabilities` | array of strings | Present only as [Requests](#requests) says. |
| `withheld` | integer | Present only for a client granted `withheld_events`: how many events of the page it was not sent because it cannot read their type. Never present for a client granted `opaque_events`, which is sent every event and reads one it cannot as an opaque event with its type name and sequence (ADR 0015). |

A client MUST ignore a response field it does not know, in the response, its
outcome and each object only responses carry (capability
`tolerant_responses`, ADR 0015).

**Errors.** An `error` outcome has a `code` and a `message`. The code is
stable: a client MAY act on it. The message is for people: it says what
failed and what to do, and a coordinator MAY word it differently from the
reference. The vectors pin the reference's messages; a conformance run of
another coordinator compares codes only.

## Determinism

The coordinator's decisions are a pure function of its log, the command, the
request ID and the time (ADR 0043, "Determinism and replay").

- A coordinator MUST order every change through one writer. Each change is
  one or more events appended to the log, each with the next `seq`, starting
  at 1.
- A coordinator MUST persist a decision's events and its receipt before it
  applies them or answers.
- Before deciding a request, the coordinator MUST log a `lease_expired` event
  for each active lease of the current generation whose `expires_at_ms` is at
  or before the request's time, in lease ID order. Then it decides the
  request against the resulting state.
- Two coordinators that hold the same log and receive the same request at
  the same time MUST append the same events and answer the same outcome.
- A coordinator MUST NOT read a clock, a random source or a file while it
  decides. Time is the coordinator's monotonic clock in milliseconds, read
  once per request. A coordinator MUST NOT compare it with another machine's
  clock.

A coordinator starts each run with a `booted` event that names a generation
one greater than the last. Sessions and leases belong to the generation that
registered or granted them.

## Shared values

[`schema/common.schema.json`](schema/common.schema.json) defines these.

| Value | Form |
| --- | --- |
| ID | 1 to 128 ASCII letters, digits, `.`, `_` or `-`. Workspace, session, operation, source, tool and process start-token IDs are IDs. A coordinator MUST refuse another with `invalid_id`. |
| Path | A file path below the workspace root, as the filesystem resolves it: segments separated by `/`, none empty, `.` or `..`; no `\` or NUL; at most 512 bytes. A coordinator MUST refuse another with `invalid_path`. |
| Path set | 1 to 64 distinct paths. A coordinator MUST sort them and drop repeats before it records them. It MUST refuse more than 64 with `too_many_paths`. |
| Digest | SHA-256 as 64 lower-case hexadecimal characters. |
| File state | `{"type":"missing"}`, or `{"type":"present","digest":D}` with an OPTIONAL `kind` of `regular` (the default, left out) or `symlink`. |
| Observed file | `path` and `state`: a file version as a client saw it on disk. |
| Tool identity | `operation_id`, `source` (the host), `tool` (the host's tool name), `input_digest` (a digest of the tool call's canonical input). It identifies one tool call. |
| Region | A `symbol`, with `key` (1 to 8 names, outermost first, each 1 to 128 bytes without control characters), `digest`, `start_line` and `end_line`; or `lines`, with `start_line` and `end_line`. Lines are 1 to 2,000,000, one-based and inclusive. |
| Path regions | `path`, `digest` (the file version the regions were located in) and 1 to 64 `regions`. |

**Leases.** A lease has `lease_id` (the request ID of the admission that
granted it), `session_id`, `workspace_id`, `paths`, `generation`,
`expires_at_ms`, `status` (`active`, `completed`, `expired` or
`invalidated`) and, for a tool admission, `operation`. It carries
`base_unknown`, the admitted paths with no recorded version for the session,
and `regions`, when either is not empty.

**Holders.** A holder names a lease that blocks an admission: `lease_id`,
`session_id`, the conflicting `paths`, and `regions` for those it holds by
region.

## Commands

Each section gives the command's fields, its outcome and the events it logs.
Every command that names a session MUST be refused with `session_not_found`
when the session is not registered.

### `workspace_register`

Fields: `workspace_id` (ID) and `root` (the workspace's absolute,
canonical root path, not empty, without NUL).

The coordinator records the workspace and answers `workspace` with it. It
logs `workspace_registered`. It MUST refuse with `workspace_conflict` a
workspace ID already bound to another root, a root another workspace holds,
and a root nested in or enclosing another workspace's root unless it has
verified that the two are distinct worktrees.

### `session_register`

Fields: `session_id` (ID), `workspace_id` (ID), OPTIONAL `parent` (the ID of
the session that started this one) and OPTIONAL `headless` (`true` for a
session started without a person at the terminal).

The coordinator binds the session to the workspace in the current
generation, answers `session` with the record, and logs `session_registered`.
It MUST refuse an unregistered workspace with `workspace_not_found`, and a
session that names itself as its parent with `invalid_session`.

### `observe_session_liveness`

Fields: `session_id`, `process` (`pid`, a positive integer, and
`start_token`, an ID that identifies the process start and the machine's
boot) and `status` (`alive`, `exited` or `unknown`).

The coordinator records the observation at the request's time, answers
`session_liveness` with it, and logs `session_liveness_observed`. Liveness
MUST NOT extend, release or reactivate a lease. A coordinator MUST refuse an
observation of another process than the one already observed for the session
in this generation with `process_identity_mismatch`.

### `admit`

Fields: `session_id`, `paths` (a path set) and `ttl_ms` (1 to 60,000).

The coordinator admits all of the paths or none of them. A lease **holds** a
path when it is active, of the current generation and the same workspace,
unexpired at the request's time, and names the path. A session's own lease
holds a path against its own `admit` too: a manual admission is exclusive.

- When no lease holds one of the paths, the coordinator grants a lease with
  `lease_id` equal to the request ID and `expires_at_ms` equal to the
  request's time plus `ttl_ms`. It answers `admitted` and logs
  `lease_granted`.
- Otherwise it answers `conflict` with each blocking holder, in lease ID
  order, and logs nothing. A refused admission MUST NOT reserve any of its
  paths.

A coordinator MUST refuse a `ttl_ms` outside 1 to 60,000 with `invalid_ttl`,
a request ID that already names a lease with `lease_id_reused`, and a
session of an earlier generation with `stale_session`.

### `admit_tool`

Fields: those of `admit`, plus:

| Field | Meaning |
| --- | --- |
| `operation` | The tool identity of the call to admit. REQUIRED. |
| `base` | OPTIONAL. Observed files: each admitted file as the client read it from disk just before asking. A path left out is admitted with an unknown base. |
| `regions` | OPTIONAL. Path regions: where in each file the edit was located. A path left out, or whose `digest` is not the version its `base` names, is held whole. |
| `keys` | OPTIONAL, capability `versioned_keys`. Up to 64 [keyed writes](#versioned-keys). A path with a key is decided per key instead of by step 2's file versions. |

The reference coordinator also reads `overwrites`, a feature outside
protocol 1.

A coordinator MUST refuse a `base` entry for a path the admission does not
name with `invalid_base`. The coordinator decides in this order:

1. **Conflict.** A lease holds a path as for `admit`, with two differences.
   The session's own earlier admissions never hold against its tool
   call. A lease that is [separate](#separate-leases) from this admission on
   a path does not hold it. When a lease holds one of the paths, the
   coordinator answers `conflict` with each blocking holder, in lease ID
   order. It logs `write_refused` with kind `conflict`, naming the first
   holder's session as `peer_session_id`.
2. **Stale base.** For each file in `base` for which the session has a
   recorded version (its last `observe_source` of the file, or a refusal
   below), the coordinator compares that version with the file state in
   `base`. When any differ, it answers `stale_base` and admits nothing. For
   each stale file it names `read` (the session's version), `current` (the
   version in `base`) and `changed_by`: the other session of the workspace
   that last reported writing that file, when its reported version is the
   one now on disk, and otherwise `null`. It logs `source_observed` with
   origin `refused`, recording each stale file's current version as the
   session's, then `write_refused` with kind `stale_base`. A retry from that
   version is therefore admitted: a change is refused once (ADR 0005,
   ADR 0022). Each stale key of `keys`, decided as
   [Versioned keys](#versioned-keys) says, is refused in the same answer,
   under `keys`.
3. **Admitted.** Otherwise it grants the lease as `admit` does, with
   `operation` and `regions`. When the request has a `base`, `base_unknown`
   lists each admitted path that is not in `base`, or has no recorded
   version for the session, apart from a path whose base is `missing`.

The reference coordinator also lets the owner set a workspace to wait for a
holder instead of refusing at once. That policy is outside protocol 1; under
it, the coordinator logs no `write_refused` for a conflict.

The reference coordinator also holds, before step 3, a tool write to a file
that another session's interface notice lists, when the session was not yet
told of that notice. It answers `interface_held` with the notices'
`changes` and logs `interface_notices_told` with `via` `admission`, so the
retry is admitted (capability `interface_held`, issue #881). A request's
optional `called`, the names its written text calls (at most 64, each 1 to
128 bytes without control characters), holds a write the same way when a
notice changed one of them, whether or not it lists the file (capability
`interface_calls`, issue #917). This too is outside protocol 1.

A hook in a swarm pane sends `git_ignored`, the requested paths Git ignores.
With it, the reference coordinator refuses a tool write by the lead of a
running swarm when any other path is requested. It answers `lead_write` with
the swarm, those paths and the workers to hand them to, and logs nothing
(capability `lead_writes`, issue #1207). This is outside protocol 1.

After a refusal, the session's next admitted tool write logs
`refusal_settled` (see [The log](#the-log)).

#### Separate leases

Two leases on one path are separate only when both name regions located in
that path and every pair of their regions is one of these:

- two symbol regions, neither key equal to the other nor enclosing it (a key
  encloses every key it is a prefix of);
- two line regions located in the same file version whose ranges share no
  line.

Every other pair conflicts: a path held whole on either side, a symbol with
a line region, line regions of different file versions, and overlapping
line ranges. A lease's `renamed_to` keys count as symbol regions of their
path: a rename holds its new name too.

#### Versioned keys

Capability `versioned_keys` (ADR 0043, "The unit"). A **key** is
`{"type":"file","path":P}` or `{"type":"symbol","path":P,"symbol":[N, ...]}`
with 1 to 8 names, outermost first. A file key encloses every symbol key of
its path; a symbol key encloses every key whose names it is a prefix of. A
**key hash** is a digest, or `missing`. The coordinator keeps, per workspace,
each key's **version**, a sequential number it assigns to every recorded
change, and its last reported hash.

A **keyed write** has `key`, `kind` (`body_edit`, `signature_change`,
`rename`, `add`, `remove` or `replace`; a file key takes only `replace`,
`add` or `remove`), OPTIONAL `base_version` (left out for none), `base_hash`,
`observed_hash` (the key's hash on disk as the client asks) and, for a
`rename` only, `renamed_to` (the new names, in the same file). Each key, and
each new name, MUST appear once, in a path the admission names; a
coordinator MUST refuse any other with `invalid_keys`.

When the session's last refusal of the key recorded a later version than
`base_version`, that version and its hash are the base. Then each key is
decided in this order:

1. **No record.** The base is unknown: the key is admitted, its path is
   listed in `base_unknown`, and `observed_hash` is recorded as its hash at
   the next version.
2. **Changed outside any report.** `observed_hash` differs from the recorded
   hash. The key is stale with `outside_report: true`. The refusal records
   `observed_hash` at the next version as a `replace` by no session.
3. **Current.** `base_hash` equals the recorded hash, and no key enclosing
   this one changed after the base. The key is admitted.
4. **Otherwise**, [the conflict table](#the-conflict-table) decides from each
   change recorded after the base to a key in the same file.

A rename is also decided against its new name: one the coordinator records
as present, or that changed after the base, is stale. A stale key names
`key`, `version` and `hash`, the values now recorded. The coordinator keeps
the hash, at the version clock after the refusal, as the session's base for
the key, the new name included, so the same change is refused once: the base
acknowledges every change recorded so far, an enclosing key's or a hash
refreshed at its version among them. A workspace moved to another root, or
removed, drops its key records and its sessions' bases; the clock goes on.
The refusal
logs `keys_recorded` with `refused: true` before `write_refused`. An
admission logs `keys_recorded` for the keys it saw first.

#### The conflict table

The rules for step 4 are data: one cell for each relation between the
written key and a changed key (`same`; `encloses`, the changed key encloses
the written one; `enclosed`, the written key encloses the changed one;
`disjoint`), each recorded change kind and each stale write kind. A cell is
`commute`, `rekey` or `conflict`. The reference ships
[`conflict-table.txt`](../../crates/langspan-core/conflict-table.txt), the
first table of ADR 0043: every cell conflicts except a `remove` over a
`remove` of the same key and every `disjoint` cell, which commute, and a
`rename` of the same key under a `body_edit`, or of an enclosing key under
any write, which rekeys.

A coordinator MUST refuse to start with a table that has a gap or a
contradiction (a cell given twice, or `rekey` where the recorded change is
not a `rename`), and MUST NOT decide from any other rule. It logs
`conflict_table_loaded`, with the table's `sha256`, after each `booted`.

The coordinator takes the changes in version order. When every cell
commutes and at least one change is to a related key, the key is admitted,
and the lease's `rebased_over` lists each change: `key`, `from_version` (the
base), `to_version`, `kind` and the reporting `session_id`.

A `rekey` cell follows the rename, when the changes before it commute. The
new key is the `add` the rename's `report_keys` logged at the next version,
and the coordinator decides the write again as a write of that key from that
version. The rename's entry in `rebased_over` carries `rekeyed`, the key the
write now names. A coordinator MUST follow a rename of the written key only
when the write's `base_hash` is the hash the key had before the rename (for
the first rename) or the base is no older than that version (for a later
one, or a key inside a renamed key; such a key also follows a rename of a
key the coordinator had no record of), MUST follow at most 8 renames for one
write, and MUST NOT follow a rename the log records no `add` after.

Otherwise the key is stale. The stale key's `change` is the kind of
the first change that did not commute, another session's when there is one;
`changed_by` is its session and `intent` that session's intent, as data.
With no such change, `changed_by` names the session of the last change after
the base to this key or one enclosing or enclosed by it, else the key's own
last author.

### `observe_source`

Fields: `session_id`, `files` (1 to 64 observed files) and `origin`
(`read`: the host reported that the session read the files; `write`: the
host reported that the session's own write succeeded; `snapshot`: the session
was about to edit files it had no recorded version of, on a host that
reports no reads).

The coordinator records each file state as the session's version, answers
`source_observed` with `session_id` and `files` (how many it recorded), and
logs `source_observed` with the request's time. Origin `refused` is logged
only by the coordinator.

This command is protocol 1's report of a completed write: a client SHOULD
send `origin: write` with the file states after the session's write
succeeded.

### `report_keys`

Capability `versioned_keys`. Fields: `session_id` and `keys`, 1 to 64 reports
of a completed write. Each has `key`, `kind`, `hash` (the key's hash after
the write; a rename's is its new name's), `renamed_to` for a `rename`, and
OPTIONAL `enclosing`: up to 9 keys that strictly enclose `key`, each with its
`hash` after the write. A client SHOULD send every enclosing key it can hash.

The coordinator records each reported key at the next version, as a change
of its kind by the session. A rename records its old key as `missing` and
its new key as an `add`. For each enclosing key it already records, and that
the report does not change, it records the new hash at the key's current
version, without a change. A later write of an enclosing key from its old
hash is therefore stale and names the reporter. It answers `keys_reported`
with each recorded key's `key`, `version` and `hash`, and logs
`keys_recorded`. A coordinator MUST refuse a malformed report, or an
enclosing key that does not enclose its key, with `invalid_keys`.

### `observe_tool`

Fields: `session_id`, `operation` (a tool identity), `paths`, `result`
(`succeeded`, `failed` or `interrupted`) and `lease_id` (the lease the call
was admitted under, or `null`).

The coordinator records the report as evidence and answers `observed` with
the observation. It logs `operation_observed`. An observation never grants,
renews, completes or reactivates a lease. Its `lease_relation` says how it
relates to the named lease when it is recorded: `current`, `completed`,
`expired`, `invalidated`, `not_admitted` (no lease named, or none found),
`scope_mismatch` (a path the lease did not cover) or `input_mismatch` (a
tool identity different from the lease's). `concurrent_holders` lists the
other active leases that held one of the paths.

### `complete`

Fields: `session_id` and `lease_id`.

The coordinator marks the lease completed, answers `completed` with the
lease ID, and logs `lease_completed`. It MUST refuse:

| Code | When |
| --- | --- |
| `lease_not_found` | No lease has this ID. |
| `not_holder` | The lease belongs to another session. |
| `stale_lease` | The lease belongs to an earlier generation, or was invalidated. |
| `lease_expired` | The lease expired, or its `expires_at_ms` is at or before the request's time. |
| `lease_not_active` | The lease was already completed. |

### `events`

Fields: `after` (a `seq`, 0 for the start) and `limit` (1 to 1,000).

The coordinator answers `events` with up to `limit` entries of the log with
a `seq` greater than `after`, in `seq` order. Each entry is `seq` and
`event`, and with `chained_events` its [link in the chain](#the-chain). It
MUST leave out the events of a type the client cannot read under
its granted capabilities; those count against neither `limit` nor the
page's size. It MAY return fewer than `limit` entries to keep the frame
within its limit. An empty page means that no later event the client reads
exists yet. A client reads the next page from the last `seq` it received.
The command is a read: it logs nothing and is never recorded.

A coordinator MUST refuse a `limit` outside 1 to 1,000 with
`invalid_limit`.

### `state_summary` (reference coordinator extension)

Clients request the `state_summary` capability to read current session counts
and counts of prevented conflicts, landings and failed checks since `from_ms`
(Unix milliseconds). An optional `root` scopes both to the repository and its
linked worktrees. Omit it to include all workspaces. The coordinator returns a
`state_summary` outcome with the counts in `summary`.

## The log

[`schema/event.schema.json`](schema/event.schema.json) defines the event
types protocol 1 logs. The reference coordinator logs further types for its
other features, and an event page carries them to a client that reads them;
a version 10 client that names no capabilities reads most of them. The
schema admits such an extension event by its `type` alone, a string that
names no type below. A client MUST skip an event whose type it does not
know, and still read the rest of the page.

| Event | Fields | Logged when |
| --- | --- | --- |
| `booted` | `generation` | A coordinator run starts. |
| `clock_anchored` | `anchor`: `generation`, `clock_ms` (the coordinator's monotonic clock), `wall_ms` (milliseconds since the Unix epoch) | Right after `booted`, so the run's times can be placed on the wall clock. |
| `workspace_registered` | `workspace` | `workspace_register` succeeds. |
| `session_registered` | `session` | `session_register` succeeds. |
| `session_liveness_observed` | `liveness`: `session_id`, `process`, `status`, `observed_at_ms`, `generation` | `observe_session_liveness` succeeds. |
| `lease_granted` | `lease` | An admission succeeds. |
| `lease_completed` | `lease_id` | `complete` succeeds. |
| `lease_expired` | `lease_id` | A lease's expiry passes, before the next decision. |
| `source_observed` | `session_id`, `files`, `origin`, `at_ms`, `generation` | `observe_source` succeeds, or a stale base is refused (`origin: refused`). |
| `keys_recorded` | `workspace_id`, `session_id`, OPTIONAL `refused: true`, `keys` (1 to 704: `key`, `hash`, `version`, OPTIONAL `kind`) | `report_keys` succeeds, an admission sees a key first, or a stale key is refused (`refused`). An entry with a `kind` is a change at the next version; one without records a hash at the key's version, or a key's first hash at the next version. Capability `versioned_keys`. |
| `operation_observed` | `observation` | `observe_tool` succeeds. |
| `write_refused` | `session_id`, `workspace_id`, `kind` (`conflict`, `stale_base`, `unread_lines`, `commit_held` or, with the `landing_held` capability, `landing_held`, or with the `rename_held` capability, `rename_held`), `paths` (at most 64, sorted), OPTIONAL `peer_session_id`, OPTIONAL `input_digest`, OPTIONAL `renamed` (`rename_held` only: 1 to 8 of `path`, `name` and, for a rename rather than a removal, `to`), `at_ms`, `generation` | A tool admission is refused, or a commit, landing or rename is reported held. |
| `refusal_settled` | `session_id`, `workspace_id`, `kind`, `paths`, `refused_at_ms`, `outcome` (`retried_admitted`, `moved_on` or `stopped`), OPTIONAL `ms_to_next_admitted`, `at_ms`, `generation` | The session's next admitted tool write, or its stop, after a refusal. |

The state at `seq` N is the fold of events 1 to N. A coordinator MAY store
its state in any form, as long as it answers as this document says.

## Intent leases

With the `intent_lease` capability, `intent_set` and `intent_plan` accept
an optional unsigned `ttl_ms`. The daemon records `expires_at_ms` on its
generation's clock. At the deadline the intent stops contributing to plan
claims, overlaps and briefings. Zero expires immediately. Setting the intent
again with a fresh request ID renews it from the new decision time.
Expiry emits no event. Omitting the TTL sets a session-lifetime intent and
omits the deadline from both the reply and the event.

## Subscriptions

Capability `subscriptions`
([`schema/subscription.schema.json`](schema/subscription.schema.json)). A
`subscribe` request has the fields of a request, and MUST name
`subscriptions` in `capabilities`. Its command:

| Field | Meaning |
| --- | --- |
| `workspace_id`, `session_id` | The workspace whose changes it watches, and the subscribing session, whose own changes are not sent. |
| `keys` | 1 to 64 patterns, each a `key` (a [versioned key](#report_keys)) and OPTIONAL `below`. A pattern watches its key and every key that encloses it; with `below`, every key it encloses too. A file key with `below` is every key of the file. |
| `dependents` | OPTIONAL, 0 to 2: also watch each file that depends on the keys' files through the source index, up to that many edges. |
| `after_seq` | OPTIONAL, on a connection's first subscription only: the last `seq` the client has. Without it the stream starts at the newest event. A coordinator refuses one (`invalid_subscription`) that is past its newest event, that it no longer keeps every event after, or that is further behind than it sends again; the reference sends at most 4,096 events again. |

A socket connection whose first request is `subscribe` is held, as every
WebSocket connection is: it then carries further requests, `subscribe`
among them, until the client closes it. A coordinator allows at most 64
subscriptions on one connection and MAY bound its held connections; the
reference holds at most 64, apart from the connections that carry one
request each. A refused `subscribe` is answered with an `error` response
(`invalid_subscription`, `subscriptions_full`, or the code of an invalid
key) and leaves the connection open.

The coordinator writes these frames:

- **`subscribed`**: `request_id`, `version`, `after_seq` (where the stream
  starts), OPTIONAL `dependents` (the files watched through the source
  index) and `truncated` (a bound cut them).
- **`event`**: `subscriptions` (the request IDs it matched), `seq`,
  `digest` (its link in the event log's chain) and `event`, and with
  `chained_events` [`prev_digest` and `stored`](#the-chain). One frame per
  committed event that a subscription on the connection watches: an
  admission (`lease_granted`, by its symbols, or its files when it holds
  lines or a whole file), a reported write or keys first seen
  (`keys_recorded`, except one with `refused`, which records what a refusal
  told its session and changed nothing) or a file seen changed on disk
  (`disk_observed`). A subscription whose request names the capability
  `intent_frames` also gets an `intent_set` frame, and an `intent_ended`
  frame, for the intent of another session when its paths include a file
  the subscription watches (a file key, or a symbol key of that file) (ADR
  0047, issue #717). The feed reports planned work and decides nothing;
  without the capability a subscriber gets no intent frame.
- **`resync`**: `last_seq` and `reason` (`queue_full`, or `too_large` for
  an event that does not fit one frame). Every matching event up to
  `last_seq` was sent. The coordinator closes the connection after it; the
  client reads the rest with `events` after `last_seq`, then subscribes
  again.

The rules:

- A coordinator MUST write an `event` frame only after its event is stored,
  in `seq` order, and MUST NOT let a slow subscriber delay a decision.
- Delivery is at least once. A client that resubscribes with `after_seq`
  receives every matching event after it, or is refused: a coordinator MUST
  NOT start a stream after an `after_seq` it cannot follow without a gap. A
  client refused for being too far behind reads `events` after its `seq`
  first; one whose events are no longer kept reads the state again and
  subscribes without `after_seq`. A client MUST ignore a `seq` it already
  has.
- A connection's queue holds at most 256 frames. When it fills, the
  coordinator writes a `resync` and closes the connection. When a write
  misses its I/O timeout, the coordinator closes the connection without
  another frame, since part of one may have been written. A client that
  loses its connection, for that reason or any other, subscribes again
  with `after_seq` set to the last `seq` it read.
- An event of a type the client cannot read under its capabilities is not
  sent.
- An open subscription is not liveness: it neither extends nor releases a
  lease.

## The chain

Capability `chained_events` (ADR 0043, "The audit log"). The log is a hash
chain: each event's `digest` is SHA-256, as 64 lower-case hexadecimal
characters, of the hexadecimal digest it chains from followed by the
event's stored JSON. The first event chains from 64 zeros. An event after
a run that a compaction deleted chains from the digest of the run's last
event, which the coordinator keeps.

To a client that names `chained_events`, each entry of an `events` page and
each subscription `event` frame carries, beside `seq` and `event`:

| Field | Meaning |
| --- | --- |
| `digest` | The event's link in the chain. |
| `prev_digest` | The digest it chains from. |
| `stored` | The event's JSON exactly as hashed, as a string. |

A coordinator MUST send all three, except that it leaves out `digest` and
`prev_digest` on an event it has not chained yet (the reference chains the
events an earlier build wrote in the background), and `stored` on an event
it shows redacted (the reference removes secrets from a check's output when
it shows one). A client that names no `chained_events` is sent none of them
on a page.

A client checks two things:

- **That an event belongs at its place.** It recomputes `digest` from
  `prev_digest` and `stored`. This holds for every event it is sent,
  whatever its filter.
- **That nothing between two events is missing or changed.** It checks
  that each event's `prev_digest` is the `digest` of the one before it.
  This holds only across a range with no event left out. A subscription
  filters by key and a page leaves out the types a client cannot read, so
  for this check the client reads `events` naming both `chained_events` and
  `opaque_events`: such a page leaves out no type. A jump in `seq` whose
  `prev_digest` is not the previous event's `digest` is where a compaction
  deleted events.

The chain shows that the log changed after a person wrote down its head; it
does not prevent the owner's account from changing it, nobody signs it, and
the coordinator sends the head nowhere.

## Scenario vectors

Each file in [`vectors/`](vectors/) is one scenario
([`schema/vector.schema.json`](schema/vector.schema.json)):

| Field | Meaning |
| --- | --- |
| `description` | What the scenario shows. |
| `log` | The log before the first step, as `seq` and `event` entries. |
| `steps` | The requests, in order. Each has `now_ms` (the coordinator's time when it decides the request), `request` (the request frame), `reply` (the expected outcome) and `log` (the entries the request appends, with their `seq`). A step MAY have `frame`: the outcome as it is sent to a client of the request's version and capabilities, and the response's `capabilities` when it carries them. |

To replay a vector against a coordinator:

1. Start the coordinator from the vector's `log`.
2. For each step, at time `now_ms`, send `request`.
3. Check that the outcome equals `reply`, and that the entries the
   coordinator appended equal the step's `log`. When the step has `frame`,
   check the response frame's `outcome` and `capabilities` against it. For
   an `error` outcome of another coordinator than the reference, compare
   `code` only.

To add a vector, write its `request` steps with `"reply": null` and
`"log": []`, run `LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run --test
protocol_conformance`, which fills both from the reference, then review
`git diff docs/protocol` and list the file below. A committed vector has no
`null` reply: the suite compares each with what the reference answers.

The vectors:

- [`vectors/versioning.json`](vectors/versioning.json): a version 3 client
  that names no capabilities beside a protocol 1 client, each answered in
  its own shape; a name the coordinator does not know is answered with the
  names it granted; the old client's unreported edit is refused once.
- [`vectors/sessions.json`](vectors/sessions.json): registration, liveness,
  and refusals of an unknown workspace and a malformed request ID.
- [`vectors/admission.json`](vectors/admission.json): all-or-none
  admission, completion by the holder only, admission after completion.
- [`vectors/expiry.json`](vectors/expiry.json): expiry at its time, logged
  before the next decision; liveness does not extend a lease.
- [`vectors/stale-base.json`](vectors/stale-base.json): a stale base
  refused once with the writer named, then admitted; an unknown base.
- [`vectors/regions.json`](vectors/regions.json): two sessions on separate
  symbols of one file; an enclosing symbol and a whole-file edit conflict.
- [`vectors/versioned-keys.json`](vectors/versioned-keys.json): a nested
  write refreshes the enclosing keys, so a stale write of one names the
  writer; a rename holds its new name.
- [`vectors/conflict-table.json`](vectors/conflict-table.json): a remove
  over a peer's remove commutes and lists what it was rebased over; a body
  edit over a peer's body edit conflicts and names its kind.
- [`vectors/conflict-rekey.json`](vectors/conflict-rekey.json): a body edit
  over a peer's rename follows it to the new name, and `rekeyed` names it.

The reference suite replays each vector through the wire decoder and the
decision core in process, as the store applies them, and checks every
request, outcome and event against the schemas. `tests/transport_conformance.rs`
sends each vector's requests to a running reference coordinator over the
socket and over the WebSocket, checks every reply against the response
schema, and requires the two transports to answer each step alike; a running
coordinator reads its own clock, so that suite compares times by presence.
Neither covers the `events` command against the vectors; the daemon's own
tests (`tests/daemon_contract.rs`) cover it through a real socket.
[The conformance suite](#conformance-suite) replays the vectors against any
coordinator, with their times, and checks the envelope's `replayed`,
`generation` and `lease_valid`.

The TypeScript client's tests (`clients/typescript/test/conformance.test.ts`)
replay each vector through the client against a running reference
coordinator. They compare each outcome with `reply`, and the protocol 1
events the steps appended, read with `events`, with each step's `log`.
[The embedding guide](embedding.md#what-a-running-coordinator-changes) lists
what that run compares by presence.

## Conformance suite

`langspan conformance run VECTORS -- ADAPTER [ARG...]` replays every vector
of the folder `VECTORS` against a coordinator and exits 1 when one fails.
A vector gives the log to start from and the time of each decision, and the
wire protocol carries neither. So the coordinator under test sits behind an
**adapter**: a program that takes both on its standard input. An
implementer writes the adapter around their coordinator's decision code,
without its clock or its socket.

The suite starts the adapter once for each vector, with the arguments given.
Each line on the adapter's standard input and output is one JSON object of
at most 1,048,576 bytes. Standard error is for people.

1. The first input line is `{"log": [...]}`, the vector's starting log. The
   adapter starts a coordinator whose log holds exactly these entries, and
   writes nothing.
2. Each later input line is `{"now_ms": N, "request": {...}}`: a request
   frame, and the coordinator's time when it decides the request. The
   adapter writes one line, `{"response": {...}, "log": [...]}`: the
   response frame as that request's client is sent it, and the entries the
   request appended, with their `seq`. A coordinator that logs extension
   events leaves them out of this replay, so that `seq` counts protocol 1
   entries only.
3. When its input ends, the adapter exits with status 0.

The suite waits 10 seconds for each answer and for the exit, then stops the
adapter and fails the vector. For each step it checks, in this order:

- `outcome` equals the step's `reply`, or its `frame`'s `outcome` when the
  step has one. An `error` is compared by `type` and `code` only. A step
  without `frame` names the capabilities that gate its reply's fields, so
  the reply is what its client is sent.
- `version` and `request_id` are the request's, and `replayed` is `false`.
  `version` is not compared on an `error`.
- `generation` is that of the starting log's last `booted` entry. An
  `error` MAY carry 0.
- `lease_valid` is `true` for an `admitted` outcome whose lease is active,
  of this generation and ends after `now_ms`, and `false` for another
  `admitted` outcome and for `completed`. It is either boolean for an
  `observed` outcome that names a lease, and `null` otherwise.
- `capabilities` equals the `frame`'s, when the step has one: both absent,
  or the same names.
- The appended entries equal the step's `log`.

Then, for a step whose expected outcome is not an `error` and whose command
is not `events`, the suite checks [retries](#requests):

- It sends the same line again. The answer has the same outcome,
  `replayed: true` and no appended entry.
- It sends the vector's first request under this step's request ID, when
  the two commands differ. The answer is `request_id_conflict`, with no
  appended entry.

`langspan conformance adapter` is the reference coordinator as an adapter:
`langspan-core` held by a host that keeps the
[embedding rules](embedding.md#embed-the-reference-engine), with no store
and no clock. An implementer can send it the same lines and compare.
`tests/conformance_suite.rs` runs the suite against it, and against a second
coordinator written in Python from this document
(`tests/fixtures/conformance/sessions_coordinator.py`), which has
registration and liveness only: it passes `sessions.json` and fails
`admission.json` at the first `admit`.

The suite does not open the socket or the WebSocket, and so checks none of
[Transport](#transport), nor [subscriptions](#subscriptions) and the
`events` command. For a coordinator that serves the socket, the TypeScript
client's run above checks those against the same vectors.

## Schemas

The schemas use JSON Schema draft 2020-12. The suite checks them with the
subset that `tests/support/json_schema.rs` implements, which fails on any
keyword outside it.

- [`schema/request.schema.json`](schema/request.schema.json): a request
  frame and each command.
- [`schema/response.schema.json`](schema/response.schema.json): a response
  frame and each outcome.
- [`schema/event.schema.json`](schema/event.schema.json): a log entry and
  each event.
- [`schema/subscription.schema.json`](schema/subscription.schema.json): the
  `subscribe` request and the frames that follow it.
- [`schema/common.schema.json`](schema/common.schema.json): the shared
  values.
- [`schema/vector.schema.json`](schema/vector.schema.json): a scenario
  vector.

A schema says what a frame looks like. Rules it cannot state, such as the
character set of an ID or the order of a path set, are in this document, and
the coordinator enforces them with the codes above.
