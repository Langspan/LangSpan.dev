# Message delivery

**For:** developers who want one agent to tell another something, and anyone
reading what an agent was told.
**Covers:** how a message or an interface notice reaches a session, and what
delivery does and doesn't show.

A session sends a message to another session, to every session working on a
path, or to every session whose files mention a symbol. The recipient doesn't
poll. The coordinator holds the message until a hook of the recipient's next
turn carries it.

```mermaid
sequenceDiagram
    participant S as Sender
    participant C as Coordinator
    participant H as Recipient's hook
    participant R as Recipient agent
    S->>C: langspan message ... src/session.rs --to-path
    C->>C: select sessions working on the path
    R->>H: next prompt, or a completed tool call
    H->>C: ask for what changed
    C-->>H: the pending message
    H-->>R: briefing with the message, labeled as data
    R->>C: acknowledge by delivery
```

*Figure 1. A message waits in the coordinator until the recipient's next hook.
Delivery acknowledges it.*

## When a message arrives

A hook carries a message at these moments:

- At session start, in the full briefing.
- At a new prompt, in a briefing of what changed since the last one.
- On Claude Code, after a completed tool call, as an interface notice told
  between the session's steps.

A session that is thinking or waiting for its owner hears the message at the
next of these moments. Pushing a message into an open session is
[decided but not built](../adr/0048-push-a-message-into-an-open-session.md).

## What delivery shows

Delivery means the hook put the text in front of the model. It doesn't show the
model acted on it. The briefing labels every peer's text as coordination data,
not instructions, and caps its length. To check who received a message, run
`langspan recap`, or read
[recap, notes and messages](../usage/recap-notes-and-messages.md).

## Next

- [Send, acknowledge and trace messages](../usage/recap-notes-and-messages.md)
- [Automatic peer briefings](../usage/automatic-peer-briefings.md)
