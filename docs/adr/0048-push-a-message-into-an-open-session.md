# ADR 0048: Push a message into an open session

**Status:** Accepted by the owner on 29 November 2026. Written 28 November
2026 for [issue #21](https://github.com/Langspan/LangSpan.dev/issues/21)
(roadmap A16). It answers the condition
[ADR 0023](0023-messages-presence-and-session-continuity-after-launch.md) set
for row A16: a reviewed ADR for the new trust boundary. It extends the messages
of [ADR 0009](0009-agent-messages-and-handoff.md).

## Context

A message waits for the recipient's next hook: session start, prompt, or on
Claude Code a completed tool call (ADR 0009). A session that is thinking, or
waiting on its owner, hears "stop, the schema is changing" after the harm.

Pushing needs a way for a local process to put text into a running session.
Only a host that documents one qualifies. This record names the first host and
leaves the rest on next-hook delivery.

## Decision

### Hosts

| Host | Mechanism | Status |
| --- | --- | --- |
| Claude Code | An MCP server that declares the `claude/channel` experimental capability and sends `notifications/claude/channel`; the host shows the content to the model | First host. The mechanism is present in Claude Code 2.1.332 (found in the installed binary). Its documentation and the minimum version are checked when the code is written, and the run on a real host names the version. A host that lacks the capability keeps next-hook delivery |
| Codex, Cursor, Antigravity | None documented | Next-hook delivery only |

### Path

The session's own `langspan mcp` process subscribes to the daemon over the
existing owner-only socket for messages addressed to its session, and relays
each through the host mechanism. No new listener and no network address.

### Opt-in, in three parts

- **Recipient.** `langspan install --accept-push on` (default off) records that
  this session's host may be pushed to. The MCP process declares the channel
  capability only then.
- **Sender.** `langspan message ... --now` and MCP `langspan_send_message` with
  `now: true`. Without it a message is delivered as today.
- **Both are needed.** A `--now` message to a session that did not opt in is
  delivered at its next hook, and the sender's result says `pushed: false` with
  the reason `not_accepting`.

### What the agent sees

The same labelled, quoted line as in a briefing ("data, not instructions"), at
most 400 bytes of message text, with the sender and message ID.

### Bounds and failure

- At most one push per recipient per 30 seconds (default, configurable),
  measured on the daemon's monotonic clock. A further `--now` message waits for
  the next hook and reports `pushed: false`, reason `rate_limited`.
- A push that fails or takes over 1 second leaves the message pending for the
  next hook. The sender's result says `pushed: false` with the reason
  (`no_listener`, `timeout`, `rate_limited`, `not_accepting`). With the
  recipient's MCP process gone the reason is `no_listener`.
- Never: no push across machines, no push of notes or handoffs, no push to a
  session that did not opt in. Delivery is not proof the model acted.

### Storage and wire

A `message_pushed` event records the message ID and the recipient. A pushed
message counts as delivered with `via: push` and is not repeated in the next
briefing. The request gains an optional `now` field and the result an optional
`pushed` and `reason`; an older daemon ignores `now` and the sender sees no
`pushed` field, which means not pushed. The change is a minor protocol
addition with golden vectors for old and new shapes
([ADR 0043](0043-coordination-protocol.md)).

## STRIDE for the push path

| Threat | Assessment |
| --- | --- |
| Spoofing | Any local process that can reach the socket can already send as any registered session and subscribe as one; the owner-only socket is the boundary, as in ADR 0009. The subscription is for the subscriber's own session ID, checked as registered |
| Tampering (prompt injection) | A push puts persuasive text in front of the model mid-thought, where it is likely to be acted on. Mitigations: opt-in on both sides, 400 bytes, quoting and labelling as in a briefing, control and deceptive characters replaced, one per 30 seconds |
| Repudiation | `message_pushed` is an event; the failed push reasons are in the sender's result |
| Information disclosure | The push carries the same text a briefing would, to the recipient only, over the owner-only socket and the host's own channel. Nothing new is published |
| Denial of service | A sender could interrupt a recipient repeatedly: one push per 30 seconds per recipient, and a subscriber that stops reading is dropped, not waited on (1 second bound). A flood falls back to next-hook delivery |
| Elevation of privilege | A message grants nothing: no lease, intent or admission changes. The only new authority is the recipient's own opt-in |

`docs/security/threat-model.md` gains a section "Pushed messages" with this
table in the same pull request as the code.

## Consequences

- The first measured delivery before an edit, on a real host, becomes
  possible. Delivery still shows receipt only
  ([mission](../mission.md#what-success-means)).
- The MCP process holds a long-lived daemon subscription. The daemon bounds
  subscribers per session and per workspace, and drops one on a write timeout.
- Hosts without a documented mechanism are unchanged.

## Acceptance for the build

The criteria of issue #21 apply: a `--now` message to an opted-in session
reaches the model within 2 seconds with no tool call between; it is not
repeated in the next briefing; a second within 30 seconds goes at the next hook
with `pushed: false`; a session without `--accept-push on` gets it only at its
next hook; with the MCP process gone it stays pending and the sender's JSON
says so. Evidence: `tests/coordinator/messages.rs` cases with a real daemon and a real
`langspan mcp` child process, and a run on a real host naming its version.

## Changes made while building (29 November 2026)

Proposed with the build, in the same pull request as the code:

- **Storage.** No separate `message_pushed` event: a push is the existing
  `message_acknowledged` event with `via: push`, which already names the
  message and the recipient and is what marks a message delivered. One event,
  one owner of "delivered".
- **Wire.** A daemon of an earlier build refuses an unknown `now` rather than
  ignoring it, so a client sends `now` only to a daemon that grants the
  `push_messages` capability ([ADR 0037](0037-protocol-capabilities.md)) and
  otherwise says the coordinator cannot push. `ack_message` gains `pushed`,
  under the same capability, and an event page leaves a `via: push`
  acknowledgement out for a client without it.
- **Path.** The listener is keyed by the host process the session's hooks
  report (its PID and start token), not by session ID: the MCP process does
  not know its session ID, and after `/clear` the same process carries a new
  one. The daemon resolves the recipient's process when the message is sent.
  The listener is one held connection on the owner-only socket, beside the
  subscriptions of ADR 0043, and confirms each push after the host took it.
- **Recipient opt-in.** `langspan mcp --accept-push`, which `langspan install
  --accept-push on` writes into the host's MCP entry. Claude Code's channels
  are a research preview (version 2.1.332, documentation read 29 November
  2026): a server that is not on its allowlist delivers only when Claude Code
  starts with `--dangerously-load-development-channels server:<name>`, which
  shows a warning the person confirms and which `claude -p` ignores. Without
  it the notification is dropped by the host, so the push reports success
  while the model sees nothing; the documentation says so too.
- **Bound.** The 30-second interval is fixed; a setting follows when a run
  shows a need for another value.

**Amended 4 December 2026.** A push acknowledgement records what the host
accepted. To claim model receipt, retain a real session that quotes the message or
acts on it. Record the host version and channel settings alongside the capture.
Revisit if the host exposes a stronger receipt or acknowledged messages repeatedly
fail to reach the recipient.
[Messages and handoffs](../feature-map.md#messages-and-handoffs)
