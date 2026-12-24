# How LangSpan works

**For:** anyone who wants the mental model before using LangSpan or reading
its reference.
**Covers:** the parts of LangSpan, what happens on one hook call, and where the
CLI, the MCP tools and the terminal workspace fit.
**Before you start:** no setup needed. To see the flow on your machine, run
`langspan demo` ([quickstart](../quickstart.md)).

## Terms

These words mean one thing each throughout the docs.

| Term | Meaning |
| --- | --- |
| Agent host | The program an agent runs in, such as Claude Code or Codex. |
| Session | One agent conversation, with an ID such as `claude-code.4f2a…`. |
| Workspace | One checkout of a repository that LangSpan coordinates. The first hook in a Git repository registers it. |
| Hold | A session's claim on a file or symbol while its edit runs. Another session's overlapping edit is refused until the hold ends. |
| Briefing | The short summary of related work a hook gives an agent at session start and at each prompt. |
| Coordinator | The local process that decides every hold and keeps the state. |

## The parts

LangSpan is one executable, `langspan`. Your agent host runs its hooks around
each tool call, and every hook asks one local coordinator.

```mermaid
flowchart LR
    Host["Agent host"] -->|"runs before and after a tool"| Hook["langspan hook"]
    Hook -->|"request on a Unix socket"| Coord["Coordinator"]
    Coord -->|"appends events"| State[("SQLite state")]
    Coord -->|"reads status and diffs"| Git["Git"]
    Coord -->|"briefing, refusal or notice"| Hook
    CLI["langspan CLI"] -->|"same operations"| Coord
    MCP["langspan mcp"] -->|"same operations"| Coord
    Line["Status line"] -->|"reads counts"| Coord
```

*Figure 1. Hooks, the CLI, the MCP server and the status line all call the same
coordinator, which is the only writer of the state.*

| Part | Runs as | Does |
| --- | --- | --- |
| Hooks | `langspan hook HOST`, started by the host for each tool call | Turn the host's event into a request, and carry the answer back to the agent as a briefing, a refusal or a notice. |
| Coordinator | `langspan daemon`, a login service that `langspan setup` installs | Decides holds, keeps sessions, messages and checks, and answers only your user, on an owner-only Unix socket. |
| State | A SQLite database in your state directory, by default `~/.local/state/langspan` | Records every change as an appended event. Current state is derived from the events. |
| Git | Your own `git` | Supplies the facts about files and branches. LangSpan reads it without writing your index: around a shell command it asks Git with its own copy of the index, kept in the state directory. It changes your branch or index only through a command you run, such as `langspan commit --mine`. |
| CLI and MCP | `langspan COMMAND` and `langspan mcp` | Offer the same operations to you and to agents that call tools. |
| Status line | `langspan statusline`, run by Claude Code or Grok Build | Shows how many agents are working, what needs you and the conflicts prevented today. |

## One hook call

Before the host runs a write, its hook asks the coordinator to admit the
edit. The coordinator answers within the hook's deadline, and the hook tells
the host to go ahead or to refuse.

```mermaid
sequenceDiagram
    participant Host as Agent host
    participant Hook as langspan hook
    participant C as Coordinator
    participant S as SQLite state
    Host->>Hook: PreToolUse: Edit src/session.rs
    Hook->>C: admit: session, paths, symbols
    C->>S: read holds and versions
    alt no overlap, current version
        C->>S: append admission event
        C-->>Hook: admitted, hold granted
        Hook-->>Host: allow
    else another session holds it
        C-->>Hook: refused, holder named
        Hook-->>Host: deny, with the reason for the agent
    end
    Host->>Hook: PostToolUse: edit done
    Hook->>C: complete the admission
    C->>S: append completion, hold ends
```

*Figure 2. An edit is admitted or refused before the host writes the file. The
hold ends when the edit completes.*

The coordinator refuses an edit for one of three reasons:

- Another session holds the file or the symbol the edit touches.
- The edit starts from a version of the file the agent didn't read.
- The edit would change lines another live session wrote in the last 30
  minutes, and this session hasn't read the file.

Each refusal names what was found and the next step: read the file again,
retry later, or choose other work. The choice stays with the agent. A
workspace can instead [wait briefly for an active hold](../usage/coordination-policies.md).

If a hook can't reach the coordinator within its deadline, it makes no
decision. The host then applies its own permission rules, and the hook
records the call's coverage as `unavailable`. A hook that finds no coordinator
starts one, unless `LANGSPAN_AUTOSTART=off` is set or a login service owns that
state directory.

## What an agent sees

This earlier capture shows the activity reported by the hooks. Two real Claude
Code sessions share one checkout; one has read two files, the other has read
and edited `src/session.rs` and sent a message about `src/login.rs`:

![Archived terminal capture: two agents active, one lane each. The upper lane shows one Read card for two files; the lower lane shows a Read, an Edited card for src/session.rs and a Sent a message card, not received yet. Nothing is held yet.](../assets/dashboard/live/two-sessions-working.png)

*Two sessions working in one checkout ([how it was captured](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/live-view-scenes/README.md)).*

The hooks put coordination data into the agent's context at four moments.

```mermaid
flowchart LR
    Start["Session start"] -->|"full briefing"| Agent["Agent context"]
    Prompt["Each prompt"] -->|"what changed since"| Agent
    Write["Before a write"] -->|"refusal, if any"| Agent
    Step["After a tool call"] -->|"interface notice"| Agent
```

*Figure 3. Briefings arrive at session start and each prompt; a refusal
arrives with the write it refuses.*

Every briefing labels peers' text as coordination data, not instructions, and
caps its length. On Claude Code, interface notices also arrive after each
batch of tool calls. [Automatic peer briefings](../usage/automatic-peer-briefings.md)
lists what each briefing contains.

## What stays on your machine

The coordinator, the state and the source index are local. Nothing leaves
your machine unless you turn on
[sharing through a Git remote](../usage/share-context-through-a-git-remote.md),
which publishes work metadata, not source contents. Coordination is
cooperative: it covers edits that go through the hooks, and a write outside
them can bypass it ([limits](limits.md)).

## Next

- [The shared checkout](shared-checkout.md): how a write is checked against
  the other sessions' work.
- [Commit your own lines](commit-mine.md): how `langspan commit --mine` picks
  the session's hunks.
- [Land on the integration branch](land-and-promote.md): how commits reach the default
  branch, and what stops the line.
- [Message delivery](message-delivery.md): how one session's message reaches
  another.
- [Architecture and decisions](../architecture.md): the full design record.
