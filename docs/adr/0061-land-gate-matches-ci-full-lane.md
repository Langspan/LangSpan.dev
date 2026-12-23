# ADR 0061: Verification before and after a trunk push

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: the build, six local shards and pull request checks
before the push, the ban on the fast lane and the 1–2 minute target. These
run after each trunk push, and main needs their full results. Build-once
sharding where measured and the existing benchmark triggers stand. Promotion
was removed on 23 December 2026
([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion-removed-23-december-2026)).
Accepted process decision for this repository, 1 December 2026.
Builds on [ADR 0054](0054-landing-gate-declared-in-the-repository.md) (repository
gate) and [ADR 0060](0060-land-throughput-under-a-fat-gate.md) (exact-tree gate
kept; throughput by packing lands). It does not weaken the exact-tree land
proof ([ADR 0007](0007-check-evidence-integration-and-landing.md)).

## Presubmit and postsubmit

**Amendment (4 December 2026, owner P0,
[issue #1184](https://github.com/Langspan/LangSpan.dev/issues/1184)).**
D1 supersedes the 1 December decision to run CI's full lane before pushing
to trunk. The combined tree gets a bounded Tier 1 under the push turn.
Each trunk push then runs the full build, lint and six Linux test shards
on GitHub, alongside the frozen decision oracle, TypeScript and workflow
audit. Under D4 the promotion snapshot still runs the full suite and
needs green required checks before it can merge into main.

The owner reported four hours without a landing. Docs-only candidates
failed timing-sensitive tests under load that passed alone. The earlier
sample recorded a 17.4-minute gate, a 2.1-hour median commit-to-trunk
time and four real defects in 11 failed runs. Rebuilding all test binaries
after a one-line library change took 232 seconds, including a 70-second
library rebuild tracked by #1186. [Landing measurements](../plans/fast-landing-gate.md)

Tier 1 reads file names from the fetched trunk tip to the combined commit,
including both sides of renames. All candidates check the committed files for content problems and run
the generated-docs checks, source ratchets, model-reference check and rendered task-skill size check.
Changes to workflow files run actionlint. Rust inputs
add workspace format and a type check of changed packages. Shared Cargo
inputs select the workspace. Use a warm target outside the verifier's
checkout. The 60-second land timeout bounds the command. Inside it, a
59-second deadline covers path selection and both parallel lanes. Selection
gets three seconds. Each check has its own timeout. Exhausting any limit
refuses the push.

A failed postsubmit opens or comments on the open `trunk-red` issue with
the SHA, run link, failed jobs' results and available Rust test names.
Stop landings and promotion. The owner reverts through Tier 1 and closes
the issue when the repaired tip passes Tier 2. The issue writer has only
issue permission. Automatic refusal in `promote`, including outstanding
auto-merge requests, is tracked in
[#1269](https://github.com/Langspan/LangSpan.dev/issues/1269).

The not-rocket-science rule applies to the checks required at each branch.
Google's TAP uses presubmit and postsubmit testing. Chromium's CQ pairs
presubmit with a revert policy for regressions discovered after landing.
GitHub's merge queue checks the combined candidate before updating the
protected branch. [Hoare's rule](https://graydon2.dreamwidth.org/1597.html),
[Google continuous integration](https://abseil.io/resources/swe-book/html/ch23.html),
[ChromiumOS breakage policy](https://www.chromium.org/chromium-os/developer-library/guides/testing/breakages-and-flakes/),
[GitHub merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue).

### Measured cost on the owner's Mac

Wall seconds on an Apple M6, toolchain 1.100.0, based on `f8894b55`.
The docs candidate added text to the landing plan. The Rust candidate then
added one line to `src/lib.rs`. Each column is one observation per command
in a fixed checkout with a persistent external target. Both candidates
ran every command for comparison. The production selector omits Cargo on
docs and scripts. The limit column gives each selected step's wall timeout.

| Step | Docs only (s) | One Rust line (s) | Limit (s) |
| --- | ---: | ---: | ---: |
| Generated docs | 0.03 | 0.05 | 2 |
| Engineering knowledge | 0.03 | 0.11 | 2 |
| Fixed sleeps | 0.05 | 0.08 | 2 |
| Workflow syntax (when changed) | 0.06 | 0.01 | 2 |
| Workspace format | 1.78 | 3.01 | 9 |
| Source ratchets | 2.69 | 3.79 | 10 |
| Committed content and relative links | 14.66 | 16.34 | 24 |
| `cargo check --locked -p langspan` | 0.35 | 2.75 | 55 |
| `cargo clippy --locked --all-targets -- -D warnings` | 0.25 | 50.08 | Tier 2 |
| Frozen base decision oracle (two exact tests) | 28.24 | 13.34 | Tier 2 |
| One warm core library unit test (`authority::tests`) | 0.11 | 0.13 | Tier 2 |

The 50.08-second clippy sample includes time waiting for the target lock.
The unit sample reused a linked core test binary in the same directory.
The frozen oracle makes its own checkout. Its first Rust run passed in
757.22 seconds while the machine's landing-priority process suspended
the worker compiler. The table gives its uninterrupted repeat.

The static steps have 51 seconds between them. Cargo runs beside them and
gets 55 seconds. Including selection, the longest declared path is
58 seconds. In a fresh detached checkout of the one-line candidate with
warm dependencies, all-target clippy took **76.23 seconds** and
`cargo check --locked -p langspan` took **50.12 seconds**. Checkout
creation was outside both measurements, as it is outside the gate.
This is why Tier 1 uses the changed-package check. Five runs of the configured
gate on the same docs-only commit passed in 13.05, 12.13, 12.03, 16.05
and 10.17 seconds (median 12.13). These are gate runs on a committed
candidate. They exclude queue wait, checkout creation and push.

## Context on 1 December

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
| `LANGSPAN_BENCH_DRY_RUNS=skip` | Matches `check.yml` on `main`. No workflow runs the dry runs since `bench.yml` was removed on 23 December 2026; `cargo test --test benchmark_harness` does. |
| `LANGSPAN_CHECK_LANE=build`, then `shard` with `time:K/6` | Same split CI uses: one archive, every test in exactly one shard (`scripts/ci-shards.py`). |
| Parallel shards in one checkout | Cuts wall time; each shard extracts to its own directory so nextest metadata does not race. |
| Cheap pull-request checks beside the build; TypeScript beside the shards | fixed-sleeps, ratchets, zizmor and actionlint overlap the build. Content still runs first so it does not scan TypeScript's `node_modules`. The TypeScript client overlaps the shards and reuses the build-lane binary. |
| Keep TypeScript, content, ratchets, workflow audit and lint steps | Those remain land-proof coverage from pull-request workflows. |
| Forbid `LANGSPAN_CHECK_LANE=fast` | A fast-lane-only gate let full-lane-only failures through on 28–29 November 2026. |

The original regression tests required the local build and all six shards.

### Two-tier verification

**Amended 4 December 2026.** ADR 0065 supersedes the earlier proposal to
run selected test binaries or a full fallback during Tier 1. Run tests
that exceed the hard limit outside the push turn. The full verifier keeps
CI coverage, including the build and shards. Record the tree, policy
revision, platform, first failures and expected and completed shards.
An empty or partial run cannot certify Tier 2.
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
the script at the same path. The replacement assertions in `tests/land_gate_ci.rs`
cover the declared steps, their critical path and the hosted full lane.

## Consequences on 1 December

- A warm gate with a shared `LANGSPAN_GATE_TARGET_DIR` aims for wall time near
  CI's sharded full lane (target **1–2 minutes** on a warm dogfood machine),
  not an hour-long serial `full` run.
- Skipping dry runs matches CI's required path. A dry-run regression shows
  only in a local run, not in the land proof.
- Local parallel shards can contend for CPU and ports more than CI's
  one-shard-per-runner layout. Shard logs under the gate target directory
  name which shard failed.
- Exact-tree landing and the single push turn are unchanged
  ([ADR 0060](0060-land-throughput-under-a-fat-gate.md)).
