# ADR 0059: Dispatch agents from an issue queue

**Status:** Superseded by: [ADR 0063](0063-start-a-crew-from-langspan.md),
23 December 2026. `langspan dispatch` and everything below was removed; the
command names `langspan swarm start` instead. `"dispatch"` in `config.json` is
accepted and ignored, and the files under `dispatch/` in the state directory
stay where they are, unread.
Implementation decision, 30 November 2026
([issue #883](https://github.com/Langspan/LangSpan.dev/issues/883), part of
[issue #877](https://github.com/Langspan/LangSpan.dev/issues/877)). Builds on
[ADR 0049](0049-wake-an-agent-for-an-untaken-message.md) (starting Claude
Code unattended), [ADR 0054](0054-landing-gate-declared-in-the-repository.md)
(the integration branch and `Fixes #N`) and the work-mix policy of issue
#741.

## Context

LangSpan's own backlog is worked by up to ten Claude Code sessions in one
shared checkout. Until 30 November 2026 a hand-written loop chose and
started them: a shell script, a Python model picker and a backlog refill
script, about 150 lines outside the product. The owner's rule is "we use
what we ship", and the loop kept failing in ways the product already
handles: duplicate copies of it ran at once, it counted agents by matching
process arguments, and its prompt was hard-coded in shell.

What the loop does is small and stable: work through an ordered queue of
GitHub issues, skip what is blocked, parked, already worked on or waiting
for another issue, hold one agent per area and a 70/20/10 share of
features, bugs and enablers, choose a model per issue, retry an issue that
is still open on a stronger model with a diagnosis first, and refill the
queue when it runs dry.

## Decision

**`langspan dispatch run --queue FILE --max N` keeps up to N agents
working through the queue in the checkout. `langspan dispatch status`
shows what it started.**

- **Choosing is a pure function** (`choose` in `src/dispatch.rs`), tested
  without I/O. It reads the queue in order and starts an issue only when
  it is open, not an epic, not labeled `blocked` or `needs-owner`, nobody
  works on it, every issue it needs is closed or fixed on the integration
  branch, its `area:` label is under the work-mix policy's `per_area`, and
  for a bug or an enabler, fewer agents of its class work than its share of
  N (at least 1). Features have no cap. A retry of an issue that a commit
  on the integration branch already fixes waits for the issue to close.
- **The inputs are what the product already reads.** The integration
  branch and remote come from `.langspan/land.json`, the shares and the
  area limit from `.langspan/work-mix.json` on that branch, open issues
  from `gh api` through the person's own `gh`, and `Fixes #N` from that
  branch's newest 300 commits with the landing gate's parser. Agents
  working now are the live hosts this dispatcher started and the
  coordinator's live headless sessions in the workspace, each process
  once, with the issue its prompt names. So an agent started by hand
  or by another loop holds its slot and its issue, and a coordinator that
  cannot be asked fails the pass, which starts nothing.
- **The model** is the issue's `model: NAME` label on a first attempt;
  otherwise the strong model (`--strong-model`, `opus` by default) for a
  retry, a `security` issue, a `size: L` feature or a
  `P1` bug, and the default (`--model`, `sonnet`) for the rest. The strong
  model runs at effort `high`, any other at `medium`.
- **Starting an agent is wake's path.** The host is Claude Code, found on
  `PATH` as `wake enable` finds it. The command line is fixed: `-p`,
  `--model`, `--effort` and `--setting-sources project,local`, plus
  `--settings FILE` when the owner names one with `--host-settings`. No
  trust, bypass or permission-skipping flag is ever passed, and
  `dispatch` refuses to start when the checkout's project or local
  settings, or that file, set `permissions.defaultMode` to
  `bypassPermissions`. The host runs in the checkout, in a process group of
  its own, with the prompt on its standard input and its output in a log
  in the state directory.
- **The agents' own sign-in.** `dispatch run` refuses to start agents
  unless `CLAUDE_CONFIG_DIR` names an absolute folder other than
  `~/.claude`. Only the variable is read; LangSpan never reads what the
  folder holds.
- **Off by default, behind the owner's switch.** Agents start only while
  `"dispatch": true` is in the state directory's `config.json`, the file
  that holds `owner_grants`. It is read before each pass, so setting it
  back to `false` stops new starts without stopping the agents that run.
  `--dry-run` says what one pass would start and needs neither the switch
  nor the sign-in.
- **The prompt is a template in the repository**,
  `.langspan/dispatch.md` by default, or the files `--prompt` names, joined.
  `{issue}`, `{repo}`, `{attempt}` and `{log}` (the last attempt's output
  log) are filled in, and the text after a `<!-- retry -->` line is given
  only on a retry. Issue text never enters the prompt; the agent reads the
  issue itself.
- **One loop per state directory.** The loop holds a lock in
  `dispatch/loop.lock`; a second one is refused and names the first.
- **Records.** Each start is a line of `dispatch/started.jsonl`: the
  host, the issue, the attempt, the model, the host's process identity, the
  time and the log. The number of attempts comes from it, and there is no
  cap. The prompt given is kept beside the log. A line without the host was
  recorded by LangSpan < 0.29 and is reported as such, not read.
- **Refill.** With `--refill N`, a pass that leaves more than 2 slots free
  appends up to N open issues to the queue file, highest first by their
  priority labels (`P1`, `P2`, `moscow: must`, `moscow: should`,
  `roadmap`, `bug`), then oldest first. Issues in the queue or in the
  `--parked` file, epics and held issues are left out.

**Amended 4 December 2026.** If another attempt on the same issue, tree and inputs
cannot succeed, park the issue. Report the failing check, tree and next action.
Resume when the cause changes. Keep transient retries in the attempt record.
Revisit if dispatch repeats a known failure or leaves a repaired issue parked.
[Permanent defense](../engineering-standard.md#every-failure-leaves-a-permanent-defense)

**Amended 6 December 2026.** Each new start also records its repository,
checkout root and a digest of the issue title and body. A check or its
supervisor uses `dispatch record-failure` to identify a terminal failure
by issue and attempt. It supplies the checked working tree, the check
definition file and blob ID, the cause, and whether that cause is
deterministic or transient. Host exit codes and log text cannot supply
that classification. Earlier starts and attempts without a report keep
their retry behavior.

Dispatch keeps these reports in the private local `dispatch/failures.json`
file. A deterministic report parks only the latest attempt in that checkout
and repository while all three inputs match. A different report for that
attempt or `dispatch retry ISSUE` releases it. Replaying the original
report preserves the release. Status keeps transient failures in the
attempt history after another worker starts.

**Amended 6 December 2026.** Reserve working slots for each class with
ready work. The owner approved 20% features, 40% bugs and 40% enablers
for this engineering phase. Dispatch uses the mix on the integration
branch. Round each share down, then give the remaining slots to the
largest fractional remainders. Break ties in bug, enabler, feature order.
Count agents already working toward their class's reservation.

Fill reservations in queue order. Lend each unused slot to the ready
class with the largest percentage divided by its agent count after the
proposed start. On a tie, take the earlier queued issue. Apply the same
area and issue checks to every start.

## Consequences

- The dispatcher's rules are the product's, tested with real Git, a real
  coordinator and the real binary (`tests/dispatch.rs`) and in process
  (`src/dispatch.rs`).
- The old loop's title rules are gone: the model is chosen from labels
  only, and refill skips only epics and held issues. An issue that should
  never be started goes in the parked file or gets `blocked`.
- Agents run in the checkout itself, not in a worktree of their own as a
  woken agent does: dispatch is for a shared checkout, where LangSpan's
  hooks coordinate the agents' writes. The host's settings bound what each
  agent may do, as for wake.
- `--setting-sources project,local` keeps the person's own Claude Code
  settings out of a dispatched agent: install LangSpan's hooks in the
  checkout (`langspan hooks install claude-code`), not only for the user.

## Revisit when

Issue #977 adds an explicit Codex choice for a queue. Each attempt invokes
the same host from the checkout's resolved path, with no fallback to another
provider. Codex uses the OpenAI provider and an operator-selected model, an
agent-owned `CODEX_HOME` sign-in, trusted hooks, and a workspace-write profile
(`extends=":workspace"`) with an empty network domain allowlist, Unix sockets
under the state and temporary directories, and write access to the checkout's
canonical Git directory and common Git directory for linked shared checkouts.
A sandbox preflight probes both Git directories before starting workers so
`commit --mine` works or fails closed with the issue left pending. The
historical start records belong to Claude Code. New records name the host used.
A worker start records the process launched, not task completion.

**Amended 4 December 2026.** The Git-directory preflight above describes the
earlier profile. An enrolled Codex worker uses ADR 0062's typed operation and
sandbox boundary. Revisit if the narrow grant permits direct writes to Git
metadata. [ADR 0062](0062-codex-worker-commit-permission.md)

- Another host can be started headless with a real-host capture.
  (Cursor support was removed on 23 December 2026,
  [ADR 0032](0032-cursor-adapter.md).) Issue #980 adds Cursor: `--host cursor` runs `cursor-agent -p` with
  `--output-format text`, `--model`, and the rendered prompt as one
  argument, because that CLI's print mode does not read standard input.
  `CURSOR_HOME` is the worker's process home, because a separate
  `CURSOR_CONFIG_DIR` still reports the owner's account. `cursor-agent
  status` in that home is checked before a worker starts. The command never passes
  `--force`, `--yolo`, `--trust` or `--approve-mcps`. Workspace trust and
  per-tool approval stay with the owner. A missing sign-in starts nothing.
- Areas or classes need more than one agent each in practice: the
  work-mix policy's `per_area` already sets that.
