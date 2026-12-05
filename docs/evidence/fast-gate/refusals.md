# Landing refusals, 28 November through 4 December 2026

The shared workspace recorded 166 candidate gate runs and 61 accepted gated
landings in the seven days starting at 00:00 UTC on 28 November. That is
2.72 runs per accepted landing. The target is at most 1.2. These records
precede the change. A production week after deployment is still needed.

| UTC date | Passed | Failed | Inconclusive |
| --- | ---: | ---: | ---: |
| 28 Nov | 0 | 0 | 0 |
| 29 Nov | 1 | 1 | 2 |
| 30 Nov | 1 | 7 | 0 |
| 1 Dec | 23 | 38 | 0 |
| 2 Dec | 23 | 27 | 1 |
| 3 Dec | 2 | 1 | 3 |
| 4 Dec | 11 | 23 | 2 |
| Total | 61 | 97 | 8 |

Count the native coordinator check records named `land-gate` for
`lsd-shared` across the two retained event histories. Count receipts linked
to these checks. One more receipt named a different check. Each bisection
check counts as a run. At the outer attempt level, 92 attempts ended in
`check_failed`, 61 landed, seven reported an error, one moved and one had
nothing to land.

The [105 failed or inconclusive records](refusals-2026-11-28.tsv) cover 93
distinct candidate trees. Matching the December 4 incident log to commit
and time identifies three defect cases, three timing cases, one timing
failure with a golden mismatch, two environment failures (disk full and
a peer process) and one ratchet refusal whose underlying error was lost.
See the [incident log](../../plans/fast-landing-gate.md#22-every-gate-run-tonight)
and the [correction on the ratchet failure](https://github.com/Langspan/LangSpan.dev/issues/1180).

Saved command output and the delivery log identify the failing step or
condition in 20 more cases. Seven involved a defect, six involved benchmark
fixtures, two involved automatic checks, two stopped during compilation,
two lacked Cargo on the follower's path and one failed the TypeScript
client suite. The table gives the retained source for each. A failing test
name alone cannot establish whether the change introduced its failure.
For 75 records the cause is unavailable. Identical exit codes occurred
across several classes.

The shared base cache contains 25 base commit IDs modified in the window.
24 match targets of this workspace's attempts. Cache entries span
workspaces and subsequent runs can update them, so they cannot give an
exact rerun count. Two timed production base runs took 329 and 330 seconds.

## Five trials on the owner's Apple M6

The baseline was `c6d25ec1`. Each base trial started a fresh coordinator and
Git checkout, recorded a passing full check, refused a candidate, recorded
a failing full check on the same base, then refused a candidate with a
different named failure. A newer record on a different tree tested the
identity lookup. The gate command counted its own invocations. The table
gives end-to-end refusal times in seconds, paired as passing/failing base,
and the starting one-minute load averages. The baseline ran the base ten
times and failed the new assertion in all five trials. The changed lander
ran the base zero times. All 20 candidate refusals were expected.

| Trial | Before, s | After, s | After lookup, ms | Load before / after |
| --- | --- | --- | --- | --- |
| 1 | 0.720 / 0.620 | 0.970 / 0.767 | 15 / 15 | 4.01 / 7.72 |
| 2 | 0.655 / 0.707 | 0.637 / 0.606 | 16 / 13 | 4.49 / 7.31 |
| 3 | 0.746 / 0.665 | 0.647 / 0.669 | 19 / 29 | 4.49 / 7.31 |
| 4 | 1.038 / 3.942 | 0.884 / 0.900 | 23 / 15 | 4.53 / 7.20 |
| 5 | 1.426 / 0.549 | 0.697 / 0.910 | 20 / 19 | 4.32 / 7.20 |
| Median | 0.746 / 0.665 | 0.697 / 0.767 | 19 / 15 | |
| Range | 0.655–1.426 / 0.549–3.942 | 0.637–0.970 / 0.606–0.910 | 15–23 / 13–29 | |

The fixture uses a shell gate. The production base durations above came
from real builds. The post-change timings measure the coordinator lookup
and refusal on the fixture.

Each ratchet trial ran the Tier 1 command on a function with a 160-line
baseline. At 151 lines it exited zero with its tighten command. At 170
lines it exited one with the growth diagnostic. Frozen decisions ran its
two real tests against the same commit for both arguments with Rust 1.100.0
and a shared Cargo target. All ten frozen-decision runs passed.

| Trial | Ratchet pair before / after, s | Frozen decisions before / after, s | Frozen load before / after |
| --- | --- | --- | --- |
| 1 | 0.213 / 0.175 | 21.331 / 35.062 | 3.78 / 4.40 |
| 2 | 0.193 / 0.156 | 16.655 / 122.791 | 4.02 / 5.64 |
| 3 | 0.165 / 0.219 | 23.241 / 100.812 | 4.09 / 9.21 |
| 4 | 0.169 / 0.225 | 49.487 / 156.821 | 4.38 / 6.17 |
| 5 | 0.140 / 0.170 | 50.827 / 323.814 | 4.61 / 5.70 |
| Median | 0.169 / 0.175 | 23.241 / 122.791 | |
| Range | 0.140–0.213 / 0.156–0.225 | 16.655–50.827 / 35.062–323.814 | |

Ratchet load was 4.53 throughout. The frozen runner now resolves the
configured target before entering its worktree. Cargo can still wait for
other workers and recompile code from the fresh source path. These trials
show target reuse and a higher elapsed time.

On one retained macOS nextest inventory, baseline and changed shard
assignments produced identical filters for all 3,743 IDs including 41
ignored tests. Counts per shard were 1,350, 377, 519, 427, 617 and 412.
The build, shard and foreign-home drivers have identical contents. The
comparison uses the same inventory in both arms and runs no full suite.
