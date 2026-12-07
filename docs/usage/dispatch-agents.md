# Dispatch agents from an issue queue

You have an ordered list of GitHub issues and want a few coding
sessions working through it in one shared checkout, without starting each
one by hand. `langspan dispatch run` keeps up to N of them working
([ADR 0059](../adr/0059-dispatch-agents-from-an-issue-queue.md)).

Dispatch is off until you turn it on, and it starts agents only on their own
sign-in for the selected host.

## Before the first run

1. Sign Claude Code in once in a folder of its own, for the agents:
   `CLAUDE_CONFIG_DIR=$HOME/.local/state/agents/claude claude`, then
   `/login`. LangSpan never reads that folder.
2. Install LangSpan's hooks in the checkout:
   `langspan hooks install claude-code --apply`. Dispatched agents load
   only the checkout's own Claude Code settings, not yours.
3. Give the agents the tools they may use without asking, in a settings file
   of their own, such as `{"permissions": {"allow": ["Bash", "Edit", "Read"]}}`,
   and name it with `--host-settings`. Without it, a headless agent can use
   only what the checkout's settings allow. Dispatch refuses settings that
   skip permission prompts (`"defaultMode": "bypassPermissions"`).
4. Commit `.langspan/land.json` (the integration branch, see
   [checks and landing](checks-and-landing.md)) and, for the work mix and
   one agent per area, `.langspan/work-mix.json`.
5. Write the prompt template, `.langspan/dispatch.md`, with an editor.
   Use a file-writing tool for scripts and multiline issue bodies too.
   Pass an issue body to `gh` with `--body-file FILE`. Shell heredocs
   containing push examples can trigger the compound-command push guard.
6. Turn dispatch on: add `"dispatch": true` to `config.json` in the state
   directory (owner-only, `0600`).

## Run it

Have agents share one checkout and one build cache (for Rust, the same
`CARGO_TARGET_DIR`). If a task needs a separate worktree or build folder,
its creator removes it once the work has landed and the tree is clean.
Choose `--max` so that at most about one heavy build per three CPU cores
runs at once. Stop adding agents when load exceeds the core count or the
coordinator slows.

On a machine shared with a landing gate, start worker processes at lower
CPU priority, for example `nice -n 10 langspan dispatch run --queue queue.tsv --max 2`.
The workers inherit the dispatcher's priority. Leave the gate at its usual priority.

Write the queue, one issue a line, with the issues it waits for:

```text
# ISSUE NEEDS
826 -
882 881,880
```

See what one pass would start, then run the loop:

```sh
langspan dispatch run --queue queue.tsv --max 2 --dry-run
CLAUDE_CONFIG_DIR=$HOME/.local/state/agents/claude \
  langspan dispatch run --queue queue.tsv --max 10 --host-settings agents.json --refill 5
```

Each pass, every 120 seconds by default, starts the selected host in the checkout
for each issue it picks, with the rendered template on standard input.
`langspan dispatch status` shows whether dispatch is on, the loop's process
and the agents still running, each with its output log.

```mermaid
flowchart LR
    Queue["Queue file"] --> Pass["dispatch pass"]
    GH["gh: open issues"] --> Pass
    Trunk["Integration branch: Fixes #N"] --> Pass
    Coord["Coordinator: live headless sessions"] --> Pass
    Pass -->|"dispatch is on"| Host["Selected host in the checkout"]
    Pass --> Log["dispatch/started.jsonl"]
```

*Figure 1. Each pass reads its inputs, chooses, and starts the selected host for
each pick.*

### Run Codex

Set `CODEX_HOME` to the agents' own absolute sign-in directory outside `~/.codex`.
Sign in with Codex there and review the checkout's LangSpan hooks with `/hooks`
from the checkout's resolved path. Supply the OpenAI model available to that
account with `--model`.

```sh
CODEX_HOME="$HOME/.local/state/langspan-hosts/codex" \
  langspan dispatch run --host codex --model "$OPENAI_MODEL" --queue queue.tsv
```

Each Codex worker runs from the checkout's canonical path under a fixed
`langspan-dispatch` permissions profile that extends `:workspace` with write
access only to this checkout's canonical Git directory and common Git directory
(including linked worktrees). Its network proxy allows no domains, and its
permitted Unix sockets are limited to the coordinator's state directory and the
temporary directory. Before a pass starts workers, dispatch checks the Codex
sign-in and probes temporary-file creation inside that sandbox on both Git
metadata directories. If sign-in or the sandbox check fails, dispatch leaves
every issue pending, reports why, and starts no other host. Give the worker a
local brief through `--prompt` when the task needs issue details. Dispatch
records the host and model started for every attempt, including retries.

### Unattended Codex worker commits (ADR 0062)

Unattended Codex worker commits ([ADR 0062](../adr/0062-codex-worker-commit-permission.md))
are off by default. An owner can enable them for one registered linked
worktree and its current local branch.

```sh
langspan dispatch worker-commit status
langspan dispatch worker-commit enable --root /canonical/worktree --branch work-branch
langspan dispatch worker-commit disable --root /canonical/worktree --branch work-branch
```

An enrolled worker requests one local commit through its private channel:

```sh
langspan dispatch worker-commit request --request-id save-1 -m "Save the validated change" --path src/example.rs
```

Repeat `-m` or `--message` for each paragraph of the commit message.

The trusted writer compares completed Codex patch events with the proposed
Git tree and preserves other work in the shared index. The optional path
limits the request. Unobserved shell changes, a changed preimage, or a
mandatory check the writer cannot run safely require manual verification.
A successful request returns a SHA for normal landing. Retrying the same
request ID and payload returns its recorded result. An interrupted ref
update reports the uncertainty or the recovered SHA.

The owner policy lives outside the worker's writable roots. Revocation
serializes with Git publication and applies to already-running workers.
The worker receives no direct Git metadata write grant. A checkout without
an applicable grant follows its existing dispatch configuration.
[Verification and scope](../evidence/worker-commit-authority/README.md)

### Run Cursor

Set `CURSOR_HOME` to the agents' own directory. It may sit under your
home, and it must not be your home or `~/.cursor`. `cursor-agent status`
with only `CURSOR_CONFIG_DIR` set still reports your account, so the
worker runs with `HOME` set to `CURSOR_HOME`. Sign in there once:

```sh
HOME="$HOME/.local/state/langspan-hosts/cursor" cursor-agent login
```

Supply the model with `--model`.

```sh
CURSOR_HOME="$HOME/.local/state/langspan-hosts/cursor" \
  langspan dispatch run --host cursor --model "$CURSOR_MODEL" --queue queue.tsv
```

The worker is `cursor-agent -p --output-format text --model MODEL` with the
rendered prompt as its argument. Print mode does not read standard input.
The command does not pass `--force`, `--yolo`, `--trust` or
`--approve-mcps`. Cursor still asks for workspace trust and for tool or
MCP approval until the owner grants those in that workspace. A missing
sign-in leaves the issue pending. `--host-settings` is refused.

## What it starts

An issue starts when all of these hold:

- it is open, not an epic, and not labeled `blocked` or `needs-owner`;
- no agent works on it, counting the coordinator's live headless sessions
  whose prompt names it;
- each issue it needs is closed, or fixed by a commit on the integration
  branch;
- its `area:` has fewer agents than the work-mix policy's `per_area`.

Dispatch reserves a share of `--max` for each ready class and counts
agents already working. It rounds each share down and gives the remaining
slots to the largest fractional remainders. Ties go to features, then bugs,
then enablers. For example, with four slots and a 20/40/40 mix, dispatch
reserves one slot for features, two for bugs and one for enablers.

Dispatch fills reservations in queue order. If a class has too few ready
issues, another class can use its slots. For each spare slot, dispatch
chooses the ready class with the highest percentage divided by the number
of agents it would have after that start. Queue order breaks ties.
If work becomes ready while another class is borrowing its slot, the
running agents finish normally. Dispatch fills the reservation when a
slot opens. The skip reason says when a class has no reserved slots.
When a class exceeds a nonzero reservation, the reason gives both the
number of agents working and the reserved count.

The model is the issue's `model: NAME` label on a first attempt. A retry,
an issue labeled `security`, a `size: L` feature and a
`P1` bug get `--strong-model` (`opus`) at effort `high`; every other issue
gets `--model` (`sonnet`) at effort `medium`. Dispatch retries an eligible
open issue until it lands or a deterministic failure parks it.

### Record a failed attempt

When a check ends an attempt, report the cause from the checkout root.
Dispatch gives the host `LANGSPAN_DISPATCH_ISSUE`, `LANGSPAN_DISPATCH_ATTEMPT`
and `LANGSPAN_STATE_DIR` for this purpose. Use the exact tree
the check ran on and the Git blob ID of its definition when it ran.
For example, capture the definition with
`git hash-object --no-filters -- scripts/verify` before running the check.
`langspan check run WORKSPACE --name verify --json -- scripts/verify`
returns the checked tree in its record.

```sh
langspan dispatch record-failure 12 1 deterministic --check scripts/verify \
  --definition "$definition" --tree "$tree" --cause "Manifest lacks a package name"
```

Have the check or its supervisor report before the worker exits. Use
`deterministic` when the recorded cause will recur with the same inputs.
For a temporary outage, use `transient` and name the outage. If the cause
is unknown, leave the attempt unclassified. When a worker's sandbox limits
access to dispatch state, run the reporting command from its supervisor.

`langspan dispatch status` shows parked issues and transient retries.
Dispatch compares the working tree, the check definition and the issue's
title and body on its next pass. A change to any of them makes the issue
eligible again. Reporting a changed cause for a parked attempt also
releases it. To release a parked issue on the original inputs, run
`langspan dispatch retry ISSUE` from the checkout root. The queue's usual
eligibility rules still apply.

## Options

| Option | Default | What it sets |
| --- | --- | --- |
| `--queue FILE` | required | The issues, in order |
| `--max N` | 1 | Agents working at once, 1 to 64 |
| `--prompt FILE[,FILE...]` | `.langspan/dispatch.md` | The prompt template, files joined in order |
| `--host-settings FILE` | none | A Claude Code settings file given with `--settings` |
| `--host NAME` | `claude-code` | The host for every attempt, including retries. `codex` selects OpenAI. `cursor` selects Cursor. |
| `--model`, `--strong-model` | `sonnet`, `opus` | The two models |
| `--refill N` | 0 | Issues added to the queue when more than 2 slots stay free |
| `--parked FILE` | none | Issues refill never adds, in the queue's format |
| `--every-s N` | 120 | Seconds between passes, 1 to 3,600 |
| `--once` | | One pass, then exit |
| `--dry-run` | | One pass that starts and writes nothing |
| `--root DIR` | this directory | The checkout |

## The prompt template

The template's `{issue}`, `{repo}`, `{attempt}` and `{log}` are filled in;
`{log}` is the last attempt's output log. Text after a line
`<!-- retry -->` is given only on a retry. The issue's own text never goes
in the prompt: the agent reads the issue itself.

## Stop it

Set `"dispatch": false` in `config.json` to stop new starts; agents that run
go on. Stop the loop's process to end the loop. Only one loop runs per state
directory: a second is refused and names the first.
