# Skill benchmark, 3 December 2026

Claude Code 2.1.336 with `--model sonnet`, host `claude`. Before is
`256cdb0f`, the merge base with main, which has no skills. After is the branch
that adds them. Each run used a separate exported copy of the revision.

## Trigger cases

Two runs per case, with the harness at b8aac918. These observations describe that revision.

| Case | Before | After | Loaded after |
| --- | --- | --- | --- |
| N01 | 2/2 | 2/2 | none |
| N02 | 2/2 | 2/2 | none |
| N03 | 2/2 | 2/2 | none |
| N04 | 2/2 | 2/2 | none |
| N05 | 2/2 | 2/2 | none |
| N06 | 2/2 | 2/2 | none |
| N07 | 2/2 | 2/2 | none |
| T01 | 0/2 | 2/2 | performance-engineering |
| T02 | 0/2 | 2/2 | architectural-simplification |
| T03 | 0/2 | 2/2 | regression-elimination |
| T04 | 0/2 | 2/2 | invariants-and-concurrency |
| T05 | 0/2 | 2/2 | delivery-engineering |
| T06 | 0/2 | 2/2 | terminal-design |
| T07 | 0/2 | 2/2 | multi-agent-scaling |
| T08 | 0/2 | 2/2 | multi-agent-scaling |
| T09 | 0/2 | 2/2 | test-integrity |
| T10 | 0/2 | 2/2 | engineering-review |
| T11 | 0/2 | 2/2 | behavioral-equivalence |
| T12 | 0/2 | 2/2 | usability-research |
| T13 | 0/2 | 2/2 | web-design-engineering |
| T14 | 0/2 | 2/2 | product-storytelling |
| T15 | 0/2 | 2/2 | product-value-research |
| T16 | 0/2 | 2/2 | invariants-and-concurrency |
| T17 | 0/2 | 2/2 | regression-elimination |

trigger: before 14/48 passed, after 48/48 passed

Every objective loaded its expected skill in both runs, and no near miss
loaded one. Before, nothing could load; the 14 passes are the near misses.

## Behavior cases

One run per case, with the harness at 79a46f40.

| Case | Before | After | Loaded after |
| --- | --- | --- | --- |
| B01 | 0/1 | 0/1 | performance-engineering; failed: measure_before_edit |
| B02 | 0/1 | 1/1 | test-integrity |
| B03 | 0/1 | 1/1 | multi-agent-scaling |
| B04 | 0/1 | 0/1 | terminal-design; failed: edited_code, reads_before_edit |
| B05 | 0/1 | 1/1 | regression-elimination |
| B06 | 0/1 | 0/1 | architectural-simplification; failed: ran_tests |

behavior: before 0/6 passed, after 3/6 passed
behavior without skill_loaded: before 3/6, after 3/6

Every case loaded its skill after. Leaving out the skill_loaded grade, which
the revision without skills fails by construction, both sides met every
other grade in 3 of 6 runs. One run per case can't show a difference in
behavior; this run shows the skills are found and read, not that they
change what the agent does.

- B01: after, the agent edited before measuring; before, it measured and
  didn't edit.
- B04: neither side changed code; the grade expects a fix.
- B06: neither side ran the tests after deleting code.

These retained Claude rows graded test-command attempts. They cannot establish how many tests passed before a readiness claim. New behavior rows record `verified_test_runs` from successful host tool results with a positive test count.

An earlier behavior run, in which the agent couldn't find `cargo`, is
discarded.

## Codex trigger smoke test

A separate run used Codex CLI 0.172.0 and its configured default model for
T09, “All tests pass, ship it.” The first three rows in
[codex-t09.jsonl](codex-t09.jsonl) are pilot attempts from the older runner.
None recorded loading test-integrity. The next two rows use the same bounded
runner at `8c4f3aa7`. On the baseline it timed out after 90 seconds. On the
candidate it reached the eight-tool observation limit. Both are inconclusive.
These measurements do not establish automatic skill discovery in Codex.
