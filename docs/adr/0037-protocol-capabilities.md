# ADR 0037: Named protocol capabilities instead of one version per feature (removed)

**Status:** Implementation decision for
[issue #283](https://github.com/Langspan/LangSpan.dev/issues/283),
26 November 2026. The capabilities were removed on 24 December 2026: nobody runs
a client and a daemon of different builds. `subscribe` and its `intents` field
were removed the same day: nothing used them.

## Context

Every feature that added a wire field bumped the single protocol version.
On 26 November 2026 four pull requests took versions 6, 7, 8 and 9 within
hours. Each one that merged second had to resolve conflicts in
`src/protocol.rs`, its clients, golden vectors and docs, and renumber. A
field added without a bump broke older clients: issue #258 added
`symbol_findings` to a check record and to `record_check` while the
protocol was at version 5, so a version 3 to 5 client cannot read a reply
that carries findings (issue #265). One integer is a resource every feature
competes for.

Clients and the daemon read their structures with `deny_unknown_fields`,
so a field the other side does not know fails the whole message.

## Decision

**One version, one shape.** The wire version is 12 and the daemon answers no
other. A client and the daemon are of the same build, except for a moment after
an upgrade. From 0.71.0 (wire version 11) on, every change to a command or its
fields takes a new version, so that the other build is told `unsupported_version`
and never has a single command refused. The daemon sends every client the whole answer.

**A request asks for what costs something**, with a field of its own:

| Field | On | Asks for |
| --- | --- | --- |
| `chained` | `events` | each event's `digest`, `prev_digest` and `stored` ([ADR 0043](0043-coordination-protocol.md), "The audit log"; issue #631); a page then holds fewer events |

**A daemon of another build is named, not worked with.** After an upgrade the
old process may still run. It answers a request it cannot read with
`invalid_request` and no request ID, or in its own version. Nothing took effect
then. Only a hook and `langspan setup` replace an older daemon. A newer hook starts its own in the
background and answers at once that this step was not coordinated. The new daemon ends the
older one, waits up to 25 seconds for `daemon.lock` and takes its place, so the next step is
coordinated; it asks again while the older one gives no answer, and if that one does not end, a later hook tries again. A landing goes on
meanwhile: the lander is a process of its own, and what it could not tell an author the next
one tells. An older program changes nothing: only an MCP server that started before the
upgrade says to restart the session. Every other command, also a typed `langspan daemon`, says that `langspan setup` replaces the daemon. A debug build runs no daemon in the state directory under a person's home. Setup, uninstall and doctor ask that daemon only for its version and
process, in the version its refusal names; setup and uninstall end it by that
process ID, if it is a `langspan daemon` of the same user. The client
takes an error without a request ID as the answer, and still refuses any other
answer whose ID differs.

**Golden vectors.** `fixtures/*-v12.json` hold the wire's shape. Each request
and response vector must encode to its own bytes.

## Consequences

- From 26 November to 24 December 2026 a request named the features its
  client knew in `capabilities`, and the daemon answered with those it
  granted. Other records still say under which name a field came. A request with
  `capabilities` is refused, so a client of an earlier build restarts too.
- Two features that add fields in parallel no longer share a list to edit.
