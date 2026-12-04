# ADR 0061: Selected tests before `trunk` and the full suite before promotion

**Status:** [ADR 0065](0065-delivery-pipeline.md) supersedes the presubmit lane and its budget.
Accepted process decision for this repository, 1 December 2026.
Builds on [ADR 0054](0054-landing-gate-declared-in-the-repository.md) (repository
gate) and [ADR 0060](0060-land-throughput-under-a-fat-gate.md) (exact-tree gate
kept; throughput by packing lands). It does not weaken the exact-tree land
proof ([ADR 0007](0007-check-evidence-integration-and-landing.md)).

**Amended 4 December 2026.** The owner moved full CI parity to Tier 2. The earlier
rule table records the full gate that stays in service until the two tiers and
recovery work together. The November full-only failure remains a regression case
for promotion. [ADR 0054](0054-landing-gate-declared-in-the-repository.md)

## Context

This repository's landing gate (`scripts/land-gate.sh`) used to invoke
`scripts/check.sh` once with `LANGSPAN_CHECK_LANE=full`, dry runs included,
and every test in one process. CI's merge-queue full lane is different: it
sets `LANGSPAN_BENCH_DRY_RUNS=skip`, builds the suite once
(`LANGSPAN_CHECK_LANE=build`), and runs the tests in six parallel time
shards (`LANGSPAN_CHECK_LANE=shard`, `LANGSPAN_TEST_PARTITION=time:K/6`).
Serial dry runs and an unsharded suite made a warm land-gate take far longer
than CI's full lane on the same tree.

The gate must stay the land proof for exactly the tree that will be pushed.
It must not fall back to the pull-request fast lane.

## Decision of 1 December 2026

**The landing gate runs CI's full lane the way CI runs it: skip benchmark dry
runs, build once, then six local parallel time shards. It still covers every
pull-request check it already ran, and it never sets `LANGSPAN_CHECK_LANE=fast`.**

| Rule | Why |
| --- | --- |
| `LANGSPAN_BENCH_DRY_RUNS=skip` | Matches `check.yml` on the merge queue and on `main`. Dry runs stay in `bench.yml`. |
| `LANGSPAN_CHECK_LANE=build`, then `shard` with `time:K/6` | Same split CI uses: one archive, every test in exactly one shard (`scripts/ci-shards.py`). |
| Parallel shards in one checkout | Cuts wall time; each shard extracts to its own directory so nextest metadata does not race. |
| Cheap pull-request checks beside the build; TypeScript beside the shards | fixed-sleeps, ratchets, zizmor and actionlint overlap the build. Content still runs first so it does not scan TypeScript's `node_modules`. The TypeScript client overlaps the shards and reuses the build-lane binary. |
| Keep TypeScript, content, ratchets, workflow audit and lint steps | Those remain land-proof coverage from pull-request workflows. |
| Forbid `LANGSPAN_CHECK_LANE=fast` | A fast-lane-only gate let full-lane-only failures through on 28–29 November 2026. |

`tests/land_gate_ci.rs` encodes the standard: the gate must show the build and
shard path with dry runs skipped, and must not set the fast lane.

### Two-tier verification

**Amended 4 December 2026.** Under D1, use the fetched base's selector on the
exact combined tree. A change confined to one test selects its binary. A docs
change selects the tests that read those files at runtime. For shared source or
test support, run the fast profile and matching test binaries. Use the full suite
for an unknown path or unknown read set. The full verifier keeps CI coverage,
including the build and shards. Record the tree, policy revision, platform,
selected tests, first failures and expected and completed shards. An empty or
partial run cannot certify Tier 2.
[Tier selection and verification](https://github.com/Langspan/LangSpan.dev/issues/1184)

Under D2 run `cargo audit` and `cargo deny` when either `Cargo.lock` or
`deny.toml` changes, and daily even with no changes. D5 keeps a quarantined test
in the selection. Only its Tier 1 failure can be advisory, for at most 14 days
while its issue is open. Tier 2 still runs and reports it. Revisit if selection
repeatedly misses failures, the daily run misses an advisory, or a tree reaches
promotion without a full pass.
[Dependency checks](https://github.com/Langspan/LangSpan.dev/issues/1183)

A failed Tier 2 run stops the line and sends the breaking landing back through
Tier 1 as a revert. Promotion requires a full pass on the repaired tree. D4
keeps GitHub's `Linux` check required before merge. The observe-mode comparison
and its revisit condition are recorded in [ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion).

Change the existing assertions with the implementing issues (#1184, #1183, #1188,
#1180 and #1153). In `tests/land_gate.rs`, replace the expectation in
`a_landing_is_refused_only_for_a_failure_the_base_does_not_have` and extend
`the_gate_comes_from_the_integration_branch_not_from_the_commits_landed` to change
the script at the same path. In `tests/land_gate_ci.rs`, replace
`the_landing_gate_runs_every_check_ci_runs_on_a_pull_request` and
`the_landing_gate_runs_ci_s_full_lane_not_only_the_pull_request_lane` with
evidence of what ran at each tier or trigger. This documentation change leaves
those tests in place.

## Consequences

- A warm gate with a shared `LANGSPAN_GATE_TARGET_DIR` aims for wall time near
  CI's sharded full lane (target **1–2 minutes** on a warm dogfood machine),
  not an hour-long serial `full` run.
- Skipping dry runs matches CI's required path. A dry-run regression still
  shows in `bench.yml` and nightly, not in the land proof.
- Local parallel shards can contend for CPU and ports more than CI's
  one-shard-per-runner layout. Shard logs under the gate target directory
  name which shard failed.
- Exact-tree landing and the single push turn are unchanged
  ([ADR 0060](0060-land-throughput-under-a-fat-gate.md)).
