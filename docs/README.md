# LangSpan documentation

**For:** anyone who uses LangSpan or decides whether to try it.
**Covers:** every page in `docs/`, sorted by what you want to do. Pages for
people who work on LangSpan itself are at the end.

LangSpan lets several coding agents work in one checkout of a repository at the
same time. Its hooks brief each agent about the others' work and refuse an
edit that overlaps another session's. A lead agent can start a swarm of
agents in `tmux` panes, and LangSpan checks their combined work before it
lands.

## Find your page

The docs follow four kinds of page. Pick the kind that matches what you need
now.

```mermaid
flowchart LR
    New["New to LangSpan"] -->|"five minutes"| QS["Quickstart"]
    QS -->|"connect your host"| Hosts["Host pages"]
    Hosts -->|"do one task"| HowTo["Common tasks"]
    HowTo -->|"look up an option"| Ref["Reference"]
    New -->|"understand first"| Concepts["Concepts"]
    Concepts -->|"try it"| QS
    HowTo -->|"something failed"| Fix["Troubleshooting"]
```

*Figure 1. The usual route through the docs: try LangSpan, connect your agent
host, then go to a task or the reference.*

| You want to | Kind of page | Start with |
| --- | --- | --- |
| See LangSpan work on your machine | Tutorial | [Quickstart](quickstart.md) |
| Do one task, step by step | How-to guide | [How-to guides](#how-to-guides) |
| Look up a command, option or tool | Reference | [Reference](#reference) |
| Understand how a part works and why | Concept | [Concepts](#concepts) |
| Check a claim | Evidence | [Evidence and decisions](#evidence-and-decisions) |

## Tutorial

- [Quickstart](quickstart.md): install LangSpan, connect your agent, start a
  swarm, see a refused edit and land the result. It also covers two sessions
  you open yourself, and a demo that needs no agent.

## How-to guides

Each guide does one task and starts from its goal.

### Install and connect

| Goal | Guide |
| --- | --- |
| Install with the script, Homebrew, npm, the Claude Code plugin or by hand; verify the download; upgrade or remove LangSpan | [Install and verify](install.md) |
| Install and connect every host in one command | [Set up in one command](usage/set-up-in-one-command.md) |
| Connect one host: install, what the agent sees, check, remove, limits | [Claude Code](hosts/claude-code.md), [Codex](hosts/codex.md), [Grok Build](hosts/grok-build.md), [Cursor](hosts/cursor.md), [Antigravity](hosts/antigravity.md), [Hermes](hosts/hermes.md) |
| Every install option, project installs and the skill | [Connect a native agent](usage/connect-a-native-agent.md) |
| Run the coordinator yourself | [Start the coordinator](usage/start-the-coordinator.md) |
| Build `langspan` from source | [Build from source](usage/build-from-source.md) |
| Move a checkout, or remove a workspace | [Move, switch and remove a workspace](usage/move-switch-and-remove-a-workspace.md) |

### Run a swarm

| Goal | Guide |
| --- | --- |
| Start a lead and up to three members in `tmux` panes, and follow their tasks | [Start a swarm](usage/start-a-swarm.md) |
| Keep a few agents working through an ordered list of GitHub issues | [Dispatch agents from an issue queue](usage/dispatch-agents.md) |
| Start Claude Code headless for a message no session took up | [Wake an agent for a message nobody took](usage/wake-an-agent.md) |

### Work with several agents

[Common tasks](common-tasks.md) gives the short steps for the everyday ones:
start and stop a swarm, commit, land, message, look up and rename a name, and
take over an ended session's work.

| Goal | Guide |
| --- | --- |
| Commit only one session's lines | [Commits in a shared checkout](usage/commits-in-a-shared-checkout.md) |
| Land commits behind a check, and keep one pull request | [Checks and landing](usage/checks-and-landing.md) |
| Make a held edit wait instead of being refused | [Coordination policies](usage/coordination-policies.md) |
| Tell another session something, or read what it was told | [Recap, notes and messages](usage/recap-notes-and-messages.md) |
| Share work with teammates on other machines | [Share context through a Git remote](usage/share-context-through-a-git-remote.md) |
| Find where a name is defined and what uses it | [Look up symbols and affected files](usage/look-up-symbols-and-affected-files.md) |
| Rename or move a definition with its calls | [Look up symbols and affected files](usage/look-up-symbols-and-affected-files.md) |
| Get a desktop notice when an edit is refused | [Desktop notices](usage/desktop-notices.md) |
| Try the coordination loop from the command line | [Try the coordination loop with the CLI](usage/try-the-coordination-loop-with-the-cli.md) |
| Fix a `doctor` problem, a setup error or a refusal | [Troubleshooting](troubleshooting.md) |
| Recover after a failed or repeated command | [Retries and recovery](usage/retries-and-recovery.md) |

### See what happened

| Question | Guide |
| --- | --- |
| What are my agents doing right now? | [Status line and commands](usage/the-live-dashboard.md) |
| What happened today? | [The day so far](usage/the-day-so-far.md) |
| Which edits were refused this month? | [Refusals this month](usage/refusals-this-month.md) |
| Which refused edits still need reconciling? | [Collisions to reconcile](usage/collisions.md) |
| Did Git trouble go down after LangSpan? | [Git trouble before and after](usage/git-trouble.md) |
| What does a merged change cost in tokens? | [Tokens per merged change](usage/tokens-per-merged-change.md) |
| What did each session cost? | [Tokens per session](usage/tokens-per-session.md) |
| What did coordination do, and what did a session do after a refusal? | [The coordination report](usage/the-coordination-report.md) |
| How often did a person step in? | [Person-touches per merged change](usage/person-touches-per-merged-change.md) |
| Which work reached a merge first? | [Deliver value first](usage/value-first-delivery.md) |

## Reference

| Reference | Covers |
| --- | --- |
| [Command reference](reference/cli.md) | Every command by task, with the global options, environment variables and exit codes |
| [MCP tools](usage/mcp.md) | Every tool the MCP server offers, generated from its tool list |
| [What leaves your machine](reference/what-leaves-your-machine.md) | Every outbound path, what triggers it and what it sends |
| [Usage guide](usage.md) | Every command page, the error codes, and the anchors earlier versions used |
| [Configuration and limits](usage/configuration-and-limits.md) | Configuration keys, environment variables, retention and size limits |
| [Automatic peer briefings](usage/automatic-peer-briefings.md) | What a briefing contains and when a hook sends one |
| [Source versions](usage/source-versions.md) | How a write is checked against the version the agent read |
| [Coordination protocol](protocol/README.md) | The wire format a client or another coordinator implements, with [embedding](protocol/embedding.md) |
| [Workspace Coordination Protocol](wcp.md) | The WCP v0.1 primitives, invariants and bindings, with LangSpan conformance by item |
| [Changelog](../CHANGELOG.md) | What changed in each release |

## Concepts

| Concept | Covers |
| --- | --- |
| [How LangSpan works](concepts/how-langspan-works.md) | The parts, and what happens when an agent writes |
| [The shared checkout](concepts/shared-checkout.md) | Many agents in one working tree, and the checks a write passes |
| [Commit your own lines](concepts/commit-mine.md) | How `langspan commit --mine` picks the session's hunks |
| [Land and promote](concepts/land-and-promote.md) | How commits reach the default branch, the push turn, and what stops the line |
| [Message delivery](concepts/message-delivery.md) | How a message reaches a session, and the proposed wake |
| [The Value view](concepts/value-view.md) | What the dashboard shows about delivered work, and its sources |
| [Limits and what isn't verified](concepts/limits.md) | What coordination covers, and what the evidence does and doesn't show |
| [Security model](security/threat-model.md) | Trust boundaries and threats |
| [Architecture](architecture.md) | Components, protocol versions and the module map |

## Evidence and decisions

- [Coordination benchmark](../benchmarks/coordination/README.md): the harness
  and how to run it. Each run's results are in `docs/evidence/`, such as the
  [K1 private-decision run](evidence/k1-private-decision/README.md) and the
  [K1 shared-checkout run](evidence/k1-shared-checkout/README.md).
- [Evidence](evidence/): one folder per recorded run, with what it shows and
  what it doesn't. A real host run is labeled as one; a run with hand-written
  hook events says so.
- [Decision records](adr/README.md): each architecture decision, its context
  and its consequences, starting with
  [ADR 0001](adr/0001-local-coordination.md).

## For people who work on LangSpan

These pages are internal. They describe how the project is built, not how to
use it.

| Page | Covers |
| --- | --- |
| [Mission](mission.md) | The product hypothesis and how success is measured |
| [Positioning](positioning.md) | The public message and its claim boundaries |
| [Engineering practice](engineering.md) and [the engineering standard](engineering-standard.md) | Commands, design rules and the check behind each |
| [Product factory](factory/README.md) | Refine a raw idea, prepare GitHub work and trace releases to supported claims |
| [Agent runs and pull requests](agent-runs.md) | The owner's rules for starting agents and opening pull requests |
| [Development process](development-process.md) | Labels, review, integration, releases and metrics |
| [Writing style](writing-style.md) | How to write docs, messages and commits |
| [Implementation status](IMPLEMENTATION_STATUS.md) | What is built and what evidence is retained |
| [Roadmap](roadmap.md) | The capabilities still to build, by area |
| [Invariants](invariants.md) | The properties the code must keep |
| [Dependencies](dependencies.md) | Each dependency and why it is used |
| [Test budget](testing/test-budget.md) | What the test suite may cost |
| [Lessons](lessons.md) | Corrections from the owner, kept so they don't repeat |
| [Plans](plans/) | Working plans for changes in progress |
| [Brand assets](assets/brand/README.md) | Logos and colors |

## How these docs are organized

Each page is one kind: a tutorial, a how-to guide, reference or a concept. A
page never mixes kinds.

- A **tutorial** teaches by doing and ends with a check that it worked.
- A **how-to guide** does one task in numbered steps, and links to reference
  for the options.
- **Reference** lists every command, option, tool, output and error in tables.
- A **concept** page explains one part: a short explanation, then a diagram,
  then the detail.

Every page opens with who it is for and what it covers. Every example is the
output of a real run of `langspan`; a page says when an example was written by
hand. To change a page, follow [the writing style](writing-style.md).
