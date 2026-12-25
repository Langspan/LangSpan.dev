---
name: delivery-engineering
description: Make LangSpan's path from change to release faster and safer without weakening any check. Use when asked to make CI or CD faster, get build-verify-land under a minute, speed up the landing queue or the merge queue, handle many parallel pull requests, or stop the integration branch from going red.
---

# Delivery engineering

Measure delivery from submission to release, then remove waiting before
shortening compute. The exact-tree gate, required checks and the stop on red
stay intact.

## Load

From the [catalog](../../../docs/engineering/catalog.md): REV-005
Evidence-bound verification, REV-009 Outcome-driven engineering, VER-001
Vacuous truth, VER-007 Test integrity, VER-011 Protected acceptance criteria,
SYS-001 Liveness, SYS-002 Deadlock freedom, ORG-015 Foundation before
automation and ORG-016 Post-release outer ring. Load
`performance-engineering` for the measurement loop and
`invariants-and-concurrency` for queue changes. The CI/CD
[stretch target](../../../docs/engineering.md#stretch-targets) defines the
measurement.

## Protect first

- Keep the exact combined tree, the required checks, non-forced pushes, one
  holder at a time with a bound, and the stop when the branch goes red.
- Changing `.github/workflows/` or branch protection needs the owner's
  review. Never skip a check to save time.

## Method

1. **Separate waiting from compute.** Report cold and warm runs separately,
   and include failed attempts.
2. **Find the bottleneck** with the `performance-engineering` loop: shard
   balance, cache misses, serial steps, a slow test or queue waits.
3. **Consider batching** independent changes and speculative runs that are
   discarded when the base moves, only with the exact-tree guarantee kept.
4. **Verify the queue properties:** progress, no starvation, recovery when a
   holder dies and when the base moves.
5. **Check that the checks still run.** Compare test counts per shard before
   and after with `gate-checks test-integrity counts`.
6. **Time one change through every line** it waits in: checkout, push, CI
   queue, CI run, review and merge. Cut the longest wait, then time it again,
   because the pile moves. Name when the candidate became eligible
   and the last requirement it waited on; a passed check followed by a
   stopped follower is its own wait.
7. Read the check record for the exact tree the queue or the release will use.

## Tools

- `bash scripts/gate-checks.sh test-integrity counts LOG --summaries N` for each
  shard's counts.
- `langspan line land` checks and pushes what waits and says what it did;
  `check.log` and `lander.log` in the line's folder hold what the checks said.

## Examples

- Good: the queue waits 4 minutes for a shard holding three slow tests.
  Rebalancing by measured time cuts the end-to-end median from 11 to 6
  minutes with the same test count.
- Bad: moving slow tests to a nightly job and calling CI faster.
- Bad: retrying failed tests until green on a pull request.
- Bad: "CI takes an hour" for a two-letter fix, with no per-stage times.

## Evidence and acceptance

- End-to-end and per-stage times, before and after, with sample counts.
- The same test counts and required checks on the shipped candidate.
- Failed and retried runs included.

## Continue, stop or escalate

- Continue while a stage dominates and can shrink without losing assurance.
- Escalate any change to required checks, branch protection or what runs in
  which lane.

## Failure modes

- Counting pushes or agents as throughput.
- A faster pipeline that runs fewer tests.
