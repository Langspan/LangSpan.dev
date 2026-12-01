# ADR 0061: Land-gate matches CI's full lane as CI runs it

**Status:** Accepted process decision for this repository, 1 December 2026.
Builds on [ADR 0054](0054-landing-gate-declared-in-the-repository.md) (repository
gate) and [ADR 0060](0060-land-throughput-under-a-fat-gate.md) (exact-tree gate
kept; throughput by packing lands). It does not weaken the exact-tree land
proof ([ADR 0007](0007-check-evidence-integration-and-landing.md)).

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

## Decision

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
