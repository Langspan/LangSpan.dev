# ADR 0046: The shared checkout is the default mode

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: the default-branch rebase and push recipe in
"Landing is one step". The shared-checkout default, owned commits and
explicit isolation exceptions stand.
Owner decision, 28 November 2026
([epic #682](https://github.com/Langspan/LangSpan.dev/issues/682)). Builds on
[ADR 0026](0026-commit-guard-and-commit-mine.md) (`commit --mine` and the
commit guard) and [ADR 0007](0007-check-evidence-integration-and-landing.md)
(landing and push routing).

## Context

LangSpan supports two ways to run several agents on one repository:

- **One checkout.** Every agent edits the same working tree. LangSpan's
  hooks hold overlapping edits, and each agent commits only its own lines.
- **A worktree per agent.** Each agent has its own working tree and branch.
  LangSpan briefs each one about the others' work, but each worktree is its
  own admission domain, so no edit in one is held for an edit in another.

The docs, the README and `langspan install` described both and favored
neither. The owner based the November decision on one push-contention
benchmark and an observation from development.

**The coordination benchmark.** In the push-contention family
([benchmark README](../../benchmarks/coordination/README.md#push-contention-push_contention)),
5 agents, 3 seeds (1 to 3) per setup, so 3 trials per setup and 12 in all.
Every trial passed the combined build and landed all 5 tasks. The agent was
Claude Code 2.1.332 with model `claude-opus-5-5`, Git 2.56.0, Python 3.15.2,
LangSpan commit `d7d5c9c1b9f23293cdd360aa6e5c89e356fe65ea`. The run was on the
owner's Mac on 28 November 2026 (`bench-contention-4arm.sh`); the records
don't name its hardware model.

Totals over the 3 trials of each setup, tokens counting uncached input, cache
reads, cache writes and output, from the host's usage report:

| Setup | Tokens | Mean time until all tasks landed | Rejected pushes |
|---|---|---|---|
| `shared` | 989,114 | 28.8 s | 0 |
| `worktrees` (separate clones) | 1,378,008 | 40.5 s | 4 |
| `langspan_shared` | 1,957,821 | 36.7 s | 0 |
| `langspan` | 1,706,957 | 49.0 s | 0 |

- A plain shared checkout used 28% fewer tokens than separate clones and landed every
  task 29% sooner, with no rejected pushes where clones had 4 in 41
  attempts.
- LangSpan in a shared checkout landed every task 25% sooner than LangSpan
  with worktrees, and used 15% more tokens.

The three clone trials landed after 34 to 47 s. The report gave no confidence
interval for the differences. The owner retained the twelve trial records
locally in `contention-exp-20261128-1133/results.md` and `matrix.jsonl`.
[Benchmark inventory](../evidence/benchmark-inventory.md#coordination-and-token-cost).

**Our own development.** On 28 November 2026, the owner reported that ten
agents sharing a checkout and build directory used about half of one Mac's
memory, while six agents building in separate worktrees exhausted it. The
owner gave this estimate for one observation with different crew sizes and
build directories. The report includes no memory trace.
[Owner's account](https://github.com/Langspan/LangSpan.dev/issues/682).

**Outside the 28 November benchmark:**

- 16 or more agents in one checkout;
- any benchmark family other than push contention;
- quality and review effort, compared between the two setups.

On 29–30 November 2026, Claude Code on one Mac ran 120 trials across three
task families, four setups and five seeds at each of two and five agents
(`34860451`). The plain shared checkout passed 29 of 29 compared builds
before repair. One trial never made the required change. With LangSpan,
the shared checkout passed 30 of 30 and used about 1.45 times the tokens
per accepted task, including repair. Separate clones failed every first
build in the two signature-change families. [Shared-checkout study](../evidence/k1-shared-checkout/README.md).

On 30 November 2026, the same four setups and three families at ten agents
produced 60 completed trials (`7a7a57da`, five seeds). One interrupted
attempt was repeated. Before repair, the plain shared checkout failed one
of 15 builds and the LangSpan shared checkout failed none of 15. LangSpan
used more tokens per accepted task in all three shared-checkout comparisons.
[Ten-agent study](../evidence/k1-shared-checkout-n10/README.md).

**Amended 4 December 2026.** Use a shared checkout by default on verified host
paths. The hook can hold a recognized formatter. List the commands and hosts
covered, and warn about branch and index operations a hook cannot mediate. Before
claiming protection for an operation that can discard live peer changes, require a
hook check and a regression case. A stale refusal asks for a reread. A retry can
proceed without an observed read. The first whole-file replacement of an existing
file can get one refusal even without a recorded base.
[ADR 0011](0011-shell-writes.md)
[ADR 0022](0022-a-conflicted-file-is-refused-once.md)

Use Ship and catch up for a pull request branch. Use a worktree when the required
host path lacks verified coverage. Cursor CLI has evidence for specific events
(support removed 23 December 2026, [ADR 0032](0032-cursor-adapter.md)).
Revisit if a warned command loses peer work, a host gains coverage, or measured
repair cost changes the checkout choice.
[Ship and catch up](../feature-map.md#ship-and-catch-up)
[ADR 0032](0032-cursor-adapter.md)

## Decision

**Many agents in one checkout is LangSpan's default way of working.** The
README, the setup quickstart and the output of `langspan install --apply` and
`langspan setup` lead with it. Worktrees are the alternative, for the cases
listed later.

### What LangSpan guarantees in one checkout

For edits and shell commands that go through its hooks:

- **Overlapping edits are held.** An edit of a file or symbol that another
  session holds is refused. An edit of a file that changed since the session
  last knew it is refused once; the retry is admitted, because the refusal
  tells the session the new version, even if it hasn't re-read. A session's first edit of a file it never read through a
  reported tool has no known version, so it is admitted without comparison
  ([ADR 0005](0005-source-versions-and-stale-writes.md),
  [ADR 0012](0012-region-admission.md),
  [ADR 0028](0028-line-ownership.md)). The agent should re-read before it
  retries, or choose other work.
- **Sweeping commits are held.** A `git add -A`, `git add .`, `git commit -a`
  or similar command that would take another live session's uncommitted
  changes is held once, with the other session and its files named
  ([ADR 0026](0026-commit-guard-and-commit-mine.md)).
- **Each session commits only its own lines.** `langspan commit --mine`
  commits the session's own files and hunks from a private index, and moves
  the branch only if no other commit landed meanwhile. A hunk whose owner
  isn't known is refused, not guessed.
- **Landing is one step.** An agent's `git push` to the default branch is
  refused with the `langspan land --apply --rebase --check-again` command.
  That command takes the push turn, rebases onto the current target, runs the
  check and pushes only a fast-forward on a pass
  ([ADR 0007](0007-check-evidence-integration-and-landing.md)).
- **Formatters are announced.** Before a workspace-wide formatter runs in
  Claude Code or Codex, the session is told which other sessions' uncommitted files it may rewrite. A
  line the formatter only reflows keeps its author.

### What LangSpan doesn't guarantee in one checkout

- **A build sees everyone's work in progress.** One session's half-finished
  edit can break another session's build or tests. A failure in a file the
  session never touched can be another agent's work, and the session must
  not change that file to make its test pass.
- **Branch and index commands are not refused.** `git checkout`, `git switch`,
  `git stash`, `git reset` and `git restore` change the tree under every
  session. LangSpan records that such a command moved the checkout; it
  doesn't stop the command. Tell your agents not to run them in a shared
  checkout.
- **Writes outside the hooks bypass coordination**, as everywhere.
- **A hold doesn't establish that changes in different files are
  compatible.**

### When to use worktrees instead

Use a worktree per agent when:

- each agent needs a build and test run that other agents' unfinished edits
  can't break, such as a long benchmark or a bisect;
- an agent must switch branches, rebase or stash as part of its task;
- agents run on different branches that don't land together;
- an agent runs on a host whose hooks aren't verified on a real host, such
  as Cursor, so you can't rely on LangSpan to hold its edits; a worktree
  keeps them out of the other agents' tree.

In worktrees, LangSpan still briefs each session about the others' tasks,
edits and uncommitted interface changes, and `langspan land` combines and
checks their branches before it pushes. It doesn't hold an edit in one
worktree for an edit in another.

## Consequences

- New users start with one checkout and `langspan commit --mine`. The
  remaining items of epic #682 follow from this decision: the skill and
  briefings assume a shared checkout, a command puts one session's commits
  on its own pull-request branch, and the benchmark's default arms include
  `shared` and `langspan_shared`.
- A team that merges through pull requests needs a way to put one session's
  commits on its own branch without a second checkout. Until the command
  from epic #682 ships, that needs the team's own script.
- If the unmeasured cases (16 or more agents, other benchmark families) show
  that one checkout costs more repair or review effort, revisit this decision.
