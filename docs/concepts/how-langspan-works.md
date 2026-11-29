# How LangSpan works

**For:** people deciding whether to run LangSpan, and anyone who wants the
mental model before reading the reference.
**Covers:** the parts of LangSpan, and what happens when an agent writes a
file.

LangSpan is one executable, `langspan`. It runs the coordinator, the hooks, the
command-line interface (CLI) and a stdio server for the Model Context Protocol
(MCP). Nothing leaves your machine unless you turn on
[sharing through a Git remote](../usage/share-context-through-a-git-remote.md).

## The parts

Your agent hosts call hooks before and after their tools run. Each hook asks
the coordinator, which answers from its local SQLite state and from Git.

```mermaid
flowchart LR
    Host["Agent host<br/>Claude Code, Codex,<br/>Antigravity, Cursor"] -->|"asks before a write"| Hook["Hooks"]
    Hook -->|"request over a Unix socket"| Coord["Coordinator"]
    Coord -->|"appends events"| State[("SQLite state")]
    Coord -->|"reads status and diffs"| Git["Git"]
    Coord -->|"briefing, or deny reason"| Hook
    CLI["langspan CLI"] -->|"same operations"| Coord
    MCP["langspan mcp"] -->|"same operations"| Coord
    Dash["Live dashboard"] -->|"read-only queries"| Coord
```

*Figure 1. Hooks, the CLI and the MCP server all call the same coordinator.
The coordinator is the only writer of the state.*

- **Hooks** run inside the host's own tool cycle. They carry a decision back to
  the agent as a briefing, a refusal or a notice.
- **The coordinator** is a local process that answers only your user, on a Unix
  socket. It records every state change as an appended event.
- **The state** is a SQLite database in your state directory. It holds sessions,
  holds, edits, checks, notes and messages.
- **Git** supplies the facts about files and branches. LangSpan reads it and
  never changes your index, branch or configuration except through a command you
  run.

## What happens when an agent writes

An edit is admitted or refused before the host writes the file. A refusal names
the session that holds the file and gives the agent a next step.

```mermaid
sequenceDiagram
    participant A as Agent A
    participant B as Agent B
    participant H as Hook
    participant C as Coordinator
    A->>H: edit src/session.rs
    H->>C: ask to admit the edit
    C-->>H: admitted, A holds the file
    B->>H: edit src/session.rs
    H->>C: ask to admit the edit
    C-->>H: refused, held by A
    H-->>B: conflict notice naming A
    A->>H: edit finished
    H->>C: release the hold
    B->>H: retry the edit
    H->>C: ask to admit the edit
    C-->>H: admitted, B holds the file
```

*Figure 2. Agent B's overlapping edit is refused while Agent A holds the file,
then admitted after A's edit ends.*

The coordinator refuses an edit for one of two reasons:

- Another session holds the file or the symbol the edit touches.
- The edit starts from a source version the agent didn't read. The agent
  rereads the file and retries.

Both refusals leave the choice with the agent: reread, retry, or pick other
work. A workspace can instead
[wait briefly for an active hold](../usage/coordination-policies.md).
Coordination is cooperative: it covers edits that go through the hooks, and a
write outside them can bypass it ([limits](limits.md)).

To see this exchange without an agent, run `langspan demo`. The
[quickstart](../quickstart.md) shows its output.

## Next

- [The shared checkout](shared-checkout.md): how several agents work in one
  working tree and commit their own lines.
- [Land and promote](land-and-promote.md): how commits reach the default
  branch, and what stops the line.
- [Message delivery](message-delivery.md): how one session's note reaches another.
- [Architecture and decisions](../architecture.md): the full design record.
