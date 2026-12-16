# Workspace coordination protocol 0.1

This package specifies local coordinator discovery. The keywords MUST, MUST NOT
and SHOULD have the meanings given in RFC 2119. The package is distributed
under the repository's [Apache-2.0 license](../../../LICENSE).

## Exchange

A client MUST send one UTF-8 JSON object per LF-terminated frame, at most
65,536 bytes including LF. A local IPC connection carries one exchange.
The `langspan wcp` stdio adapter accepts successive frames and forwards
requests to the local coordinator. An unterminated or oversized stdio frame
ends the adapter with an error.

```json
{"jsonrpc":"2.0","id":1,"method":"wcp/initialize","params":{"protocolVersion":"0.1"}}
```

A request MUST supply a string, number or null ID. A successful reply MUST echo
that ID. A successful `wcp/initialize` reply MUST also carry
`result.structured.protocolVersion` equal to `"0.1"`.
A well-formed notification omits the ID and MUST receive no reply.
There are no defined server-to-client notification methods in this version.

Clients MUST read support from `result.structured.capabilities` for the
running coordinator. A value of `built` identifies an available binding in
the [bindings table](bindings.md). A value of `planned` supplies no operation.
Task and build leases are planned. When present, `conflicts.semantic` reports
direct-dependent blocking with `mode: "block"` and `maxHops: 1`.
Only `wcp/initialize` has a JSON-RPC request binding, except that a
coordinator advertising `capabilities.messages` as `built` also binds the
requests in [Messages and roles](#messages-and-roles).

## Results and errors

Both `result` and `error.data` MUST contain a machine-readable `structured`
object, a nonempty plain-English `summary` of at most 512 UTF-8 bytes and
`door` equal to `"two-way"`. Clients SHOULD branch on structured fields.
The [JSON Schema](schema.json) describes each frame, and
[messages.schema.json](messages.schema.json) each optional messaging frame,
with [examples](examples/messages.json). Transport and summary
byte limits apply in addition to schema string-length limits.

| Code | Message | When returned |
| --- | --- | --- |
| -32700 | PARSE_ERROR | A complete stdio line contains invalid JSON. |
| -32600 | INVALID_REQUEST | Invalid WCP envelope or reply too large to encode. |
| -32601 | METHOD_NOT_FOUND | An identified request names an unknown method. |
| -32602 | INVALID_PARAMS | Discovery lacks a string protocolVersion. |
| -32603 | INTERNAL_ERROR | The stdio adapter cannot obtain a matching coordinator reply. |
| -32004 | UNSUPPORTED_VERSION | The requested string version differs from "0.1". |
| -32006 | ROLE_FORBIDDEN | The session's role does not permit the operation. |
| -32007 | MESSAGE_UNDELIVERED | A message was not acknowledged: its recipient exited or `timeout_ms` passed. |

The unsupported-version error MUST include `error.data.structured.protocolVersion`
with the supported string. The last two errors carry the fields given in
[Messages and roles](#messages-and-roles); the other errors carry an empty
structured object. Parse and invalid-request errors use a null ID.

## Messages and roles

This section is optional. An implementation MAY omit it and remains a
conforming WCP 0.1 coordinator. A peer discovers it from `wcp/initialize`:
`capabilities.messages` equal to `built` means the coordinator implements this
whole section. An absent member or `planned` means it implements none of it,
and a client MUST NOT send `messages/send`, `messages/ack` or a `role` to it.

Starting worker processes is outside this protocol: LangSpan's local runner
spawns them, and a spawned worker joins like any peer, through
`sessions/register` and the leases it declares.

### Roles

`sessions/register` takes `session_id`, `workspace_id` and optional `parent`,
`headless` and `role`. `role` is `peer` (the default when omitted) or `lead`.
A lead is an ordinary peer that coordinates other sessions and does not write
code: it registers, reads state, sends messages and leaves handoffs like any
peer, but the coordinator MUST NOT grant it a file lease. A coordinator MUST
answer an unknown `role` value with INVALID_PARAMS and register nothing. A
session's role is fixed by its first registration; a later registration
that omits `role` keeps it.

ROLE_FORBIDDEN is returned when a session asks for an operation its role does
not permit: a lead asking for a file lease through any binding of Claim files,
or a session re-registering with a different role. Its structured object
carries `session_id`, the session's registered `role` and the refused
`operation` (the JSON-RPC method, or the IPC value in the bindings table,
such as `admit`). The request
changes no state.

### Message delivery

`messages/send` takes the sender's `session_id`, the recipient `to`, a
`message_id` unique per sender, a `body` and an optional `timeout_ms`
(default 60,000, at most 600,000). The coordinator injects a message only at
one of two points, which are the only inbound channel of a headless worker
such as `claude -p` or `codex exec`:

- An active recipient receives it in the response to its next hook call.
- A recipient blocked in a coordinator wait is woken: the coordinator ends
  the wait at once and its reply carries the message instead of the awaited
  outcome, which the recipient MAY wait for again.

Each injected message carries `from`, `message_id`, `seq` and `body`. The
coordinator injects a message at most once: it never writes it into a second
response or reply, whatever happens next.

The recipient acknowledges an injected message with `messages/ack`, which
takes its own `session_id`, the sender `from` and the `message_id`; its hook
adapter MAY send it once the host has the message. A message is delivered
when the coordinator records that acknowledgement, and only then. Delivery
proves the message reached the recipient, not that the recipient acted on it.
The reply's `structured` carries `from`, `message_id` and `acknowledged`: true
when this or an earlier acknowledgement delivered the message, false when the
message already had an undelivered outcome, which the acknowledgement does not
change. Acknowledging a message never injected to that session is
INVALID_PARAMS.

Ordering holds per sender-recipient pair. The coordinator numbers accepted
messages from 1 in `seq` and MUST NOT inject a message before every earlier
message of the same pair has a final outcome, so one response carries at most
one message of each pair.

The coordinator holds the `messages/send` reply until one outcome is final,
records it, and the sender observes exactly one:

- Success: the recipient acknowledged the message. `structured` carries
  `message_id`, `to`, `seq` and `via` (`hook` or `wait`).
- MESSAGE_UNDELIVERED with `reason` `recipient_exited`: the coordinator
  detected the recipient's exit, by its session ending or its liveness lost,
  before an acknowledgement. A message to an exited recipient is refused at
  once and never queued. A queued message whose recipient exits is withdrawn
  and never injected. A message injected before the exit is reported
  undelivered and never resent.
- MESSAGE_UNDELIVERED with `reason` `timeout`: `timeout_ms` passed without an
  acknowledgement. The coordinator withdraws the message in the same step,
  queued or injected; it never injects it later, and a later acknowledgement
  changes nothing.

MESSAGE_UNDELIVERED's `structured` carries `message_id`, `to`, `reason` and
`injected`, true when the message was written into a response before the
outcome, so the recipient may have seen it.

A message is never dropped without one of these outcomes. A sender that loses
the connection retries with the same `session_id`, `message_id` and identical
parameters; the coordinator answers with the recorded outcome, an undelivered
one included, or keeps waiting, and a retry never injects the message again.
The same `message_id` with different parameters is INVALID_PARAMS. The
`scenarios` in the [examples](examples/messages.json) give the ordered steps
and outcomes of an acknowledged message, an exit before injection and an exit
after injection before acknowledgement.
