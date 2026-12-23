# ADR 0047: Coordinating planned work, not only edits in progress

**Status:** Scope decision, 28 November 2026
([issue #384](https://github.com/Langspan/LangSpan.dev/issues/384)). Builds on
intents ([ADR 0004](0004-automatic-peer-briefing.md)), reserved numbers
([ADR 0044](0044-reserved-numbers.md)) and subscriptions
([ADR 0043](0043-coordination-protocol.md)). Keeps the rule of
[ADR 0042](0042-semantic-layer.md) that LangSpan does not assign, sequence or
run agent work.

**Amended 4 December 2026.** A session's intent remains advisory. The project
chooses priorities and review policy. With the owner's opt-in, dispatch selects
eligible issues and starts workers within its limits (removed on 23 December
2026). The swarm ledger records
task ownership and evidence. A review handoff carries evidence and unresolved
concerns. Promotion follows its own gate. Revisit if an intent alone starts a
worker or a handoff changes merge authority.
[ADR 0059](0059-dispatch-agents-from-an-issue-queue.md)
[ADR 0063](0063-start-a-crew-from-langspan.md)
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)

## Context

From 26 to 28 November 2026 the maintainers built LangSpan with many coding
agents at once. GitHub's merge queue, auto-merge and rulesets covered merging.
LangSpan covered what sessions were editing at that moment. Everything between
the two was a set of scripts written by hand:

- **A scheduler.** A task graph in which each task declares the tasks that
  must merge first, its expected write set, the symbols and named contracts
  it changes or reads, and an exclusive component. The scheduler starts every
  ready task that conflicts with nothing in flight. Two tasks conflict when
  their write sets overlap, they share a component or a symbol, or one
  changes a contract the other changes or reads.
- **Write-set claims.** A task that finds it needs files outside its declared
  set claims them in a file of the scripts before it edits. A conflicting task
  waits. These are not LangSpan's reserved numbers.
- **Review routing.** Review findings go back to the agent that wrote the pull
  request. A serious finding stops auto-merge; minor ones become issues after
  a round limit.
- **Flow signals.** Alarms for a pull request waiting too long or going round
  review too often, and the time each task spent blocked.

### What the run measured

The scripts logged their events. These figures come from those logs, the
merge loop's log and the repository's history. They describe one project, one
owner's Mac and about two days. The logs are retained outside this repository,
on the owner's machine, and aren't published.

- **Volume.** The first scheduler planned 121 tasks and started 114. It logged
  122 starts, 119 merges and 52 failed starts (41 tasks; each "agent ended
  without a pull request"). From start to merge, a task took a median of
  0.86 hours (n = 112, maximum 23.4 hours). The merge loop merged 140 pull
  requests.
- **Blocking.** The scheduler logged 618 decisions to hold a ready task:
  356 for a file overlap, 166 for the limit on concurrent tasks, 79 behind
  another held task and 12 for a contract (5 more behind one). The files that
  held tasks most were `tests/protocol.rs` (57), `src/main.rs` (47) and
  `crates/langspan-core/src/` (40). Of 65 tasks that were held while ready,
  38 were held by a file or contract conflict, for a median of 1.54 hours and
  116.5 hours in total. The 27 held only by the limit waited a median of
  0.42 hours and 16.3 hours in total.
- **Declared write sets were often wrong.** 23 of 120 tasks changed files
  outside their declared and claimed sets, a median of 14% of their files.
  59 of the 121 tasks could declare only their own plan file at the start,
  and got a real write set only when they claimed one.
- **Contracts.** 11 tasks declared a contract they change and 26 one they
  read. The contracts were `cli-surface`, `wire-protocol`,
  `ci-required-checks`, `mcp-tools`, `hook-replies` and `store-schema`.
- **Changes that passed alone and broke together.** The default branch's
  checks failed on 10 distinct commits, and 15 issues were opened for them.
  Of the 13 causes found, 4 were two changes to one shared list in different
  files (an event-type list, a capability list, a frozen protocol list, and
  how dashboard rows get their time), 2 were generated baselines, 2 were
  platform-dependent golden files, 1 was a version number, 3 were timing or
  platform behavior and 1 was a test check. The merge loop also logged
  22 merge conflicts on 12 pull requests and 9 merge-queue rejections on 6.
- **Rework.** 158 review findings on 59 pull requests. 30 pull requests
  needed one review round, 19 needed two and 10 needed three or more (one
  needed 12). 13 findings became follow-up issues.

**Not logged:** how long a session waited for its turn to push, the outcome
of each landing attempt, and whether a session that a briefing told about
peer work changed its next action. A dry-run simulation of the first
45 tasks predicted 29.4 hours with 4 agents and 99.8 hours sequentially; the
run finished them in 9.8 hours. The tasks' estimated hours were the weak
input, so this ADR uses no figure from the simulation.

## Decision

**LangSpan coordinates planned work as well as edits in progress, and stays
advisory for it.** Three parts of the hand-built layer move into LangSpan,
each extending something it already has. The rest stays in a project's own
tooling.

### In LangSpan

1. **Claims are intents declared before editing, and declaring one checks
   it.** A session already declares an intent on paths, shown in peers'
   briefings. The reply to `intent set` also names the live work the paths
   overlap: other sessions' intents, admissions and prompt targets in the
   same repository, across its linked worktrees, the scope briefings and
   reserved numbers ([ADR 0044](0044-reserved-numbers.md)) use. Why: 356 of
   the 618 holds in the run were file overlaps that the scheduler found
   before work started. LangSpan today reports such an overlap only at a
   briefing or at the first held write.
2. **Named contracts.** An intent may name contracts it changes and contracts
   it reads. A contract is a key the project chooses, with the same form as a
   reservation key (1 to 64 bytes of `[a-z0-9._-]`), so a key shown in a
   peer's briefing can't carry quoting or instructions. Two live intents
   conflict on a contract when one changes it and the other changes or reads
   it; both sessions are told, in the `intent set` reply and in their
   briefings. Why: 4 of the 13 causes of failures on the default branch were two
   changes to one shared list in different files. No file overlap or symbol
   match in the source index connects those changes, because the list is
   data, not a definition. The project knows which of its files form a
   contract, so it names them; LangSpan does not infer contracts. Typed
   symbol parts (rename, change a signature) remain row B17
   ([issue #33](https://github.com/Langspan/LangSpan.dev/issues/33)).
3. **Claims in the read-only feed.** A scheduler or a CI job outside LangSpan
   reads holds and writes through `subscribe` and `events --after` today.
   Intent events, with their paths and contracts, become frames of that feed,
   under a capability of their own
   ([ADR 0037](0037-protocol-capabilities.md)). The feed only reports. A
   scheduler decides what to start; LangSpan does not.

**Advisory, as intents are.** A claim holds and refuses nothing. A write
outside a session's claim goes through the hooks' usual admission and is not
refused for being unclaimed. Why: 23 of 120 tasks wrote outside their
declared sets. A refusing claim would have blocked about one task in five on
a wrong declaration, or pushed sessions to claim broadly and hold up others.
The edit-time holds of [ADR 0046](0046-shared-checkout-by-default.md) remain
the enforcement.

**Liveness.** A claim is shown while its session runs, as an intent is now,
and ends with `intent end` or the session. A claim is not a lease: it holds
no file, and declaring or renewing it extends no admission.

### In a project's own tooling

- **The scheduler itself:** the task graph, the order of dependencies, which
  task starts when, limits on concurrent agents, retries and starting agent
  sessions. LangSpan answers "what is in flight or planned that this task
  overlaps"; the project decides what to do about it.
- **Review routing and merge control:** where findings go, which ones stop
  auto-merge, round limits and follow-up issues. These act on the code host
  and its pull requests, which [ADR 0016](0016-hosted-service-features-out-of-scope.md)
  keeps out of scope.
- **Flow signals about pull requests:** age alarms, review rounds, conflicts
  per pull request and a delivery scorecard. They are the code host's data.
  LangSpan keeps counting its own events (refusals, retries, intents) in
  `report` and the dashboard's Value view
  ([ADR 0045](0045-dashboard-value-view.md)).

## Consequences

- The first slice is three issues, one per part above:
  [#715](https://github.com/Langspan/LangSpan.dev/issues/715) (the overlap
  check on `intent set`),
  [#716](https://github.com/Langspan/LangSpan.dev/issues/716) (named
  contracts) and
  [#717](https://github.com/Langspan/LangSpan.dev/issues/717) (intent frames
  in subscriptions). Each states its wire change and its tests.
- A session that never declares an intent gets no claim check, and a peer
  learns of its work only from its prompt targets and edits, as today.
- A contract is only as good as the project's naming. A change to a shared
  list that nobody names as a contract is still found only by the checks of
  the combined tree ([ADR 0007](0007-check-evidence-integration-and-landing.md)).
- Claims stay on one machine. Cross-machine metadata
  ([ADR 0006](0006-remote-awareness-through-git-refs.md)) doesn't carry them.
- Rows B17 (typed intents), B18 (planned work split into groups) and B19 (a
  queue of collided work) keep their conditions in
  [ADR 0017](0017-large-coordination-features-wait-for-measurement.md). The
  run doesn't meet them: it shows file and list conflicts, which this slice
  serves, not missed renames, and its scheduler did the grouping.
- **Revisit** when the slice has run: whether `intent set`'s overlap answer
  and contract lines change what a session does next (the
  [mission's](../mission.md#what-success-means) "a useful response"), and
  whether failures on the default branch from shared lists fall. Measure that
  with the logs above as the baseline, and log push waits and landing
  outcomes, which this run didn't.
