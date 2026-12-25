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

**One version, one shape.** The wire version is 11 and the daemon answers no
other. A client and the daemon are of the same build: a new wire field needs
no version and no name. The daemon sends every client the whole answer.

**A request asks for what costs something**, with a field of its own:

| Field | On | Asks for |
| --- | --- | --- |
| `chained` | `events` | each event's `digest`, `prev_digest` and `stored` ([ADR 0043](0043-coordination-protocol.md), "The audit log"; issue #631); a page then holds fewer events |

**A daemon of another build is named, not worked with.** After an upgrade the
old process may still run. It answers a request it cannot read with
`invalid_request` and no request ID, or in its own version. Nothing took effect
then; the client says that `langspan setup` replaces the daemon and does not ask
again. Setup, uninstall and doctor ask that daemon only for its version and
process, in the version its refusal names; setup and uninstall end it by that
process ID, if it is a `langspan daemon` of the same user. The client
takes an error without a request ID as the answer, and still refuses any other
answer whose ID differs.

**Golden vectors.** `fixtures/*-v11.json` hold the wire's shape. Each request
and response vector must encode to its own bytes.

## Consequences

- From 26 November to 24 December 2026 a request named the features its
  client knew in `capabilities`, and the daemon answered with those it
  granted. Other records still say under which name a field came. A request with
  `capabilities` is refused, so a client of an earlier build restarts too.
- Two features that add fields in parallel no longer share a list to edit.
