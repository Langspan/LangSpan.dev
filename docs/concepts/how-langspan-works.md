# How LangSpan works

**For:** anyone who wants the mental model before using LangSpan or reading
its reference.
**Covers:** the parts of LangSpan, what happens on one hook call, and where the
CLI and the MCP tools fit.
**Before you start:** no setup needed. To see the flow on your machine, follow
the [quickstart](../quickstart.md).

## Terms

These words mean one thing each throughout the docs.

| Term | Meaning |
| --- | --- |
| Agent host | The program an agent runs in, such as Claude Code or Codex. |
| Session | One agent conversation, with an ID such as `claude-code.4f2a…`. |
| Workspace | One checkout of a repository that LangSpan coordinates. The first hook in a Git repository registers it. |
| Hold | A session's claim on a whole file while one edit runs. Another session's edit of that file in the same folder waits or is refused until the hold ends. |
| Briefing | The short summary of related work a hook gives an agent at session start and at each prompt. |
| Coordinator | The local process that decides every hold and keeps the state. |
| Own folder | The copy of the project, a small Git clone, that LangSpan makes for an agent after you say yes to `langspan setup`. Codex gets one after setup has allowed its sandbox to write there. |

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
coordinator, which alone writes the database.*

| Part | Runs as | Does |
| --- | --- | --- |
| Hooks | `langspan hook HOST`, started by the host for each tool call | Turn the host's event into a request, and carry the answer back to the agent as a briefing, a refusal or a notice. |
| Coordinator | `langspan daemon`, which the first hook starts and which ends when nobody needs it | Decides holds, keeps sessions, messages and checks, and answers only your user, on an owner-only Unix socket. |
| State | A SQLite database in your state directory, by default `~/.local/state/langspan` | Records every change as an appended event. Current state is derived from the events. |
| Git | Your own `git` | Supplies the facts about files and branches. LangSpan reads it without writing your index: around a shell command it asks Git with its own copy of the index, kept in the state directory. It changes your branch or index only through a command you run, such as `langspan commit --mine`. |
| CLI and MCP | `langspan COMMAND` and `langspan mcp` | Offer the same operations to you and to agents that call tools. |
| Status line | `langspan statusline`, run by Claude Code or Grok Build | Shows how many agents are working, what needs you and today's refusals. |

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

The coordinator refuses an edit for one of four reasons:

- Another session holds the file. If the two edits are in different functions,
  the second one waits for less than a second first, and usually goes through.
- The file changed since the agent last read it.
- The edit would change lines another live session wrote in the last 30
  minutes, and this session hasn't read the file.
- The edit calls a function whose signature another session changed, and this
  session hasn't been told.

All but the first are refused once: the same edit then goes through. Each refusal names what was found and the next step: read the file again,
retry later, or choose other work. The choice stays with the agent. A
workspace can also [wait for every hold](../usage/coordination-policies.md).

A hook that finds no coordinator starts one, unless `LANGSPAN_AUTOSTART=off` is
set. If it still can't reach one, the edit goes through under the host's own
permission rules, and the agent is told that its edits aren't coordinated. If a
coordinator runs but doesn't answer in time, the edit is refused and the agent
is asked to make it again, for at most 30 seconds.

## From a commit to the main branch

After setup, each agent works in its own folder. Commits wait in one line
per project. Without a remote or your agreement to push, or with automatic
landing off, bring them into your checkout with `langspan line land`.

With automatic landing enabled and agreed, LangSpan puts what waits on the newest version of the main branch,
runs your check on it and pushes it if it passes. If it fails, LangSpan finds
the commit that breaks it, lands the others and tells its agent.
[Land on the integration branch](land-and-promote.md) shows the steps.

## What an agent sees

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

The coordinator, the state and the source index are local. LangSpan has no
server of its own; [what leaves your machine](../reference/what-leaves-your-machine.md)
lists what a command you run sends to your Git remote or GitHub. Coordination
is cooperative: it covers edits that go through the hooks, and a write outside
them can bypass it. [What LangSpan sees and what it doesn't](limits.md) says more.

## Next

- [When agents share a folder](shared-checkout.md): how a write is checked
  against the other sessions' work.
- [Commit your own lines](commit-mine.md): how `langspan commit --mine` picks
  the session's hunks.
- [Land on the integration branch](land-and-promote.md): how commits reach the default
  branch, and what stops the line.
- [Message delivery](message-delivery.md): how one session's message reaches
  another.
- [Architecture and decisions](../architecture.md): the full design record.
