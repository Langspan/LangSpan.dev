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
5. Write the prompt template, `.langspan/dispatch.md`.
6. Turn dispatch on: add `"dispatch": true` to `config.json` in the state
   directory (owner-only, `0600`).

## Run it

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
are off by default for every workspace and branch. Turning the permission on
enrolls Codex workers for one exact canonical worktree and one exact local
branch over a confined per-job request channel instead of granting direct write
access to Git metadata:

```sh
langspan dispatch worker-commit status
langspan dispatch worker-commit enable --root /canonical/path/to/worktree --branch work-branch
langspan dispatch worker-commit disable --root /canonical/path/to/worktree --branch work-branch
```

- Grants are stored in `STATE_DIR/worker-commit-policy.json` (`0600`) keyed by
  exact canonical worktree root and exact local branch (`refs/heads/<branch>`).
  No MCP tool or coordinator socket command can read or edit this file.
- `enable` refuses relative paths, symbolic links, detached `HEAD`, non-local
  refs, and any state directory or ancestor path that overlaps the checkout or
  its Git directories.
- When a worktree and current local branch are enrolled, Codex preflight probes
  inside the enrolled `langspan-dispatch` sandbox (`filesystem={}`, zero direct
  write access to `git_dir` or `git_common_dir`) that the worker cannot create,
  modify, or unlink a probe file in `STATE_DIR`, blocking launch if enrollment
  or confinement fails.
- Each enrolled Codex worker receives `LANGSPAN_WORKER_COMMIT_SOCKET` (an
  owner-only `0600` per-job Unix socket in `STATE_DIR/wc/`) and
  `LANGSPAN_WORKER_COMMIT_TOKEN` (a per-job 256-bit bearer token) and requests
  commits with:

  ```sh
  langspan dispatch worker-commit request --request-id ID -m "Commit message" [--path PATH]...
  ```

- The trusted publisher commits only lines positively attributed to the
  worker's bound session (no path-based claiming of unobserved lines, no
  session adoption, no hold overrides, no shared-index takeover), refuses
  repository-controlled mandatory hooks, filters, external diff drivers,
  `core.fsmonitor`, or local signing programs from running with trusted rights,
  rechecks revocation immediately before updating the bound local branch ref,
  and durably records request-ID-to-SHA receipts for idempotent replay and
  parent SHA recovery.
- `disable` revokes the grant on disk immediately, including for workers
  already running. Default dispatch behavior stays unchanged when no grant
  applies. Native-host Codex `workspace-write` rollout verification
  ([ADR 0062 release gates](../adr/0062-codex-worker-commit-permission.md#release-evidence-and-rollout-gates))
  remains pending separately.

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
- its `area:` has fewer agents than the work-mix policy's `per_area`;
- for a bug or an enabler, fewer agents of its class work than its share of
  `--max` (at least 1).

The model is the issue's `model: NAME` label on a first attempt. A retry,
an issue labeled `security`, a `size: L` feature and a
`P1` bug get `--strong-model` (`opus`) at effort `high`; every other issue
gets `--model` (`sonnet`) at effort `medium`. An issue keeps getting new
sessions while it stays open, with no limit; a retry waits once a commit on
the integration branch fixes it.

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
