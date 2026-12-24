# Plan: land in under a minute, deliver a change 100 times sooner

Refs [ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md),
[ADR 0060](../adr/0060-land-throughput-under-a-fat-gate.md),
[ADR 0061](../adr/0061-land-gate-matches-ci-full-lane.md),
[ADR 0007](../adr/0007-check-evidence-integration-and-landing.md) and issues
[#877](https://github.com/Langspan/LangSpan.dev/issues/877),
[#886](https://github.com/Langspan/LangSpan.dev/issues/886),
[#887](https://github.com/Langspan/LangSpan.dev/issues/887) and
[#1153](https://github.com/Langspan/LangSpan.dev/issues/1153). This plan
records the adopted design. The owner's P0 amendment caps every warm trunk gate at 60 seconds and
requires a full run for each pushed tree. The earlier estimates and proposed
test selection below are historical. [Implemented scope and measurements](../adr/0061-land-gate-matches-ci-full-lane.md#presubmit-and-postsubmit)
Every number comes from this
repository's landings on the night of 3 to 4 December 2026 on the owner's
machine, or from measurement builds made that morning. Section 9 says how to
reproduce them.

The owner asked how to get land, gate and push under a minute, then raised
the goal to a 100-fold improvement in landing and delivery. This plan answers
both. Section 6 records the owner's decisions of 4 December 2026.

## 1. The target

Each measure is per accepted change, from the commit's author time.

| Measure | Tonight | 100× | This plan |
| --- | --- | --- | --- |
| Commit to `origin/trunk` | median 2.1 h, 90th percentile 6.6 h (65 commits, 3 landings) | 76 s | under 60 s for a landing that leaves `src/` alone; about 2 min for one that changes it (D1). Median about 1.5 min, about 85× |
| Commit to `main` | 6.5 h for the 2 changes promoted; the other 63 still waited at 08:50 | about 4 min | about 20 to 30 min, about 15×. 4 min is not reachable on this machine with this suite (section 1.1) |
| One gate run, good path | 17.4 min (landing B4, 47 commits) | 10 s | Tier 1 under 60 s or about 2 min, as above; the full run behind it about 8 to 10 min |
| Gate runs per landing | 4.7 (14 runs for 3 landings) | 1 | about 1.2 (slices 1 to 3) |

A *common landing* is one worker's commits on a base whose full result is
already known, with a warm build, and no change to `Cargo.lock`, the
toolchain or the gate's own files.

The assumed limit this plan challenges: "the land proof is the whole suite on
the exact tree before the push". On this machine the whole suite takes 6,100
to 8,500 test-seconds (section 2.4). Its longest single test took 118 s. No
amount of parallelism on 12 cores fits that in 60 s. A landing under a
minute therefore needs the full suite to run behind the push, before
promotion (D1). `main` still receives only a tree whose full suite passed.

### 1.1 What reaches 100× and what cannot

- **Commit to `trunk` can come close.** More than 85% of tonight's 2.1 h was
  waiting: in a lead's batch, behind failed runs, for the push turn. Landing
  each worker's commits at once, failing only for real defects and a Tier 1
  of one to two minutes removes almost all of it.
- **Commit to `main` cannot reach 4 min here.** Two compute stages sit on
  its path: the full suite on exactly the promoted tree (8,481 test-seconds
  in B4; at best about 8 to 10 min on 12 cores) and GitHub's required
  `Linux` check (15.5 min on #1149). Removing the 5 h 55 min merge wait and
  overlapping the two gives about 20 to 30 min. Getting under 5 min needs
  the suite's slow tests cut (539 tests of 5 s or more hold 78% of its
  time), the full run spread over more machines, and a change to D4.

## 2. Baseline

### 2.1 The whole path

Times are local (UTC−6) unless marked Z. Sources: the landing records in
`~/.local/state/langspan/land-batch/lsd-shared/done/`, the land logs in the
staging directory, `gh pr view 1149 --json statusCheckRollup`, `gh run list`
and `git log` on `origin/trunk`.

| Stage | Good path (measured) | Tonight's actual | Waiting or compute |
| --- | --- | --- | --- |
| Commit to queued landing | seconds | hours: the lead batched commits for "one combined gate run" | waiting (process) |
| Queue wait for the push turn | 0 | up to one gate run | waiting |
| Fetch, combine, temporary checkout | 7 s (08:02:15 to 08:02:22) | same | compute |
| Gate on the combined tree | 17.4 min (B4); 10.7 min (merge-back gate) | 14 runs, 3 landings (section 2.2) | compute |
| Base rerun after a failure | 5.5 min (05:20:41 to 05:26:10; 07:55:35 to 08:01:05) | 2 runs | compute |
| Push and close issues | under 15 s | same | compute |
| Promotion PR checks (#1149) | Linux required check green after 15.5 min (05:41:55Z to 05:57:24Z); Windows 30.4 min | same | compute (GitHub) |
| Promotion merge | seconds with `--merge` | 5 h 55 min after the last check: the follower stopped with `previous_promotion_unknown` and the owner merged by hand at 12:07:39Z | waiting |
| Merge `main` back into `trunk` | 0 when the tree is unchanged | a full gate, 10.7 min (08:39:26 to 08:50:08), because the release commit changed the tree (section 2.7) | compute, holds the push turn |
| Release pull request (#1154) | 9.4 min (12:08:07Z to 12:17:30Z; a fixtures push restarted its checks at 12:11:32Z) | same | compute |
| Release workflow | 20.6 min (12:17:33Z to 12:38:11Z) | same | compute |

Commit to release for the two changes in 0.49.1: about 7 h, of which about
1 h 15 min is compute and the rest is waiting.

### 2.2 Every gate run tonight

| Ended | Landing | Result | Cause | Class |
| --- | --- | --- | --- | --- |
| 23:32 | batch | refused | output replaced before it was kept | unknown |
| 23:41 | batch | landed 2 changes | – | – |
| 23:49 | batch1 | refused | `No space left on device` while linking test binaries | environment |
| 00:51 | – | refused | output not kept | unknown |
| 00:56 | combined | refused | frozen core decisions: a `match` lacked the new swarm commands | defect |
| 01:19 | combined2 | refused | `ratchets.py --check`: a function got shorter than its baseline ("improved") | mechanical |
| 03:34 | A | refused | hook deadlines elapsed under load (`commit_revert`, `coordination_policy`, `briefing_delta`) | timing under load |
| 04:28 | A2 | refused | same class (`coordination_policy`, `hermes`) | timing under load |
| 05:26 | A3 | refused | same class | timing under load |
| 05:43 | A4 | refused | same class, and a hook golden file | timing under load, defect |
| 05:54 | A5 | not run | conflict in `tests/swarm/swarm_hook.rs` | conflict |
| 06:04 | A6 | landed 16 commits | – | – |
| 07:30 | B1 | refused | `store_records_and_replays_each_command_by_its_route`, core architecture test | defect |
| 08:01 | B2 | refused | a document stated a tool count; one flaky test | defect |
| 08:21 | B3 | refused | the leftover-process check matched a peer agent's `du` that named the gate's target directory (section 2.7) | environment |
| 08:39 | B4 | landed 47 commits | – | – |
| 08:50 | merge-back | passed | release commit changed the tree | required by rule |

Fourteen gate runs and two base reruns produced three landings: about 4 h of
gate time for 65 commits. Only 4 of the 11 failed runs found a defect in the
change. Four failed on timing under load, two on the environment, one on a
mechanical ratchet rule. One defect (B1) blocked the 46 other commits of its
batch for a further hour, because bisection splits landings, not the commits
inside one landing.

### 2.3 One good gate run, by phase

Landing B4 (47 commits, 08:22:00 to 08:39:20) and the merge-back gate
(08:39:26 to 08:50:08). Phase times come from Cargo's `Finished` lines,
process start times and log file times; the gate log has no timestamps of its
own.

| Phase | B4 | Merge-back | Notes |
| --- | --- | --- | --- |
| Push turn, fetch, combine, temporary worktree | about 7 s | – | `with_checkout` in `src/integrate.rs` makes a new detached worktree per run |
| Content check | a few seconds, not timed | same | whole repository |
| Frozen core decisions | 24.7 s (29.0 s in run 1) | 12.0 s | builds `langspan-core` tests in its own temporary directory |
| Format, dependency policy, advisories, unused dependencies, doc tests, test listing | about 50 s, by difference | – | the build lane took about 8 min 9 s (08:22:35 to 08:30:44) less the timed steps; `cargo audit` fetches the advisory database |
| Two clippy passes | 29.9 s + 14.0 s | 17.1 s + 11.3 s | rebuilds the workspace crates from the new path |
| `cargo doc` | 8.7 s | 7.2 s | |
| Test build (`nextest --no-run`) | 6 min 04 s (7 min 01 s in run 1) | 2 min 30 s | 272 binaries, 267 of them tests, 6.8 GB |
| Doc tests | under 1 s | under 1 s | 0 doc tests in all four crates |
| Two-developer demonstration | about 18 s | about 18 s | |
| Six test shards, 3 threads each | 414 to 509 s | 280 to 373 s | 3,595 tests |
| TypeScript client | 5 s of tests, overlapped | overlapped | |
| Leftover-process sweep, push | under 15 s | – | |
| **Total** | **17.4 min** | **10.7 min** | |

### 2.3a Build measurements

Measured with a separate target directory
(`/Volumes/Data/claude-remote/lsd/tmp/gate.noindex/fastgate`), on
`origin/trunk` at 0.49.1, between 08:50 and 09:04 with agents running and no
gate. One sample each; a gate starting stopped the series.

| Build | Wall | What Cargo did |
| --- | --- | --- |
| Cold, every dependency (`cargo test --workspace --no-run --timings`) | 435 s | 508 units. Dependencies 297 unit-seconds, the four workspace crates 4,075. The `langspan` library took 225 s on the critical path; then 272 test crates, median 11 s each, filled the remaining 177 s |
| No change, first `cargo nextest run --no-run` after it | 55 s | Cargo finished in 3.4 s; the other 52 s are not yet explained |
| No change, again | 2.4 s | |
| One line added to `src/lib.rs`, same path | 232 s | 189 units: the library 70 s (incremental), then 185 `langspan` test crates (median 7.8 s, 1,752 unit-seconds) rebuilt and relinked. The `langspan-core` test crates stayed fresh |
| One test added to `tests/claims.rs`, same path | 40 s | Cargo finished in 0.9 s; the rest is the same unexplained overhead |
| First run of a newly linked 1.2 MB test binary | 0.07 s, then 0.00 s | the macOS check of a new executable, small at this size |

What this shows:

- **A change to `src/` costs about 4 min of build even on a stable path**,
  because every `langspan` test crate depends on the library: 185 crates
  rebuild and relink. That is 69% of the 232 s. A stable path saves the
  roughly 90 `langspan-core` test crates and the dependency checks, not the
  bulk (H1 partly refuted; H2 holds for the test crates).
- **The library itself takes 70 s to rebuild incrementally** for a one-line
  change. Under 60 s for a `src/` change needs the library split or its
  incremental cost cut, not only fewer test binaries.
- **A change outside `src/` can build in seconds**: Cargo needed 0.9 s for a
  test-only change. The 40 to 55 s around it is nextest or process overhead
  to profile in slice 3.
- The gate's own test builds took 7 min 01 s, 6 min 04 s and 2 min 30 s.
  Every workspace unit was dirty each time (new worktree path, so new
  modification times); the incremental cache made the third, after a similar
  tree, faster.

### 2.4 Tests

- 3,636 tests are listed; 41 are ignored; 3,595 run, in 272 binaries
  (267 integration and unit test binaries, 4 libraries, 1 binary).
- B4's shards used 8,481 test-seconds; the merge-back's, 6,101. CI's
  macOS runners measured 1,890 s for 2,146 tests (`scripts/ci-test-times.tsv`).
  Local tests run 3 to 4 times slower than on CI: 18 test threads on 12
  cores, each test starting coordinators, Git and the `langspan` binary,
  beside other agents' builds.
- 539 tests of 5 s or more account for 6,601 of B4's 8,481 test-seconds
  (78%). 2,442 tests under 1 s account for 256 s.
- The slowest in B4: a unit test of `ownership::commit` (118 s), a `slow_`
  report test (107 s), a benchmark-harness fixture (105 s), a retention
  property test (83 s), a `slow_` landing test (83 s).
- By binary: `graph` 669 s, the library's unit tests 668 s, `commit_guard`
  554 s, `landing` 543 s, `benchmark_harness` 324 s.
- Shards balance by CI's measured times, not this machine's: B4's six ended
  between 414 and 509 s, and shard 1 ran 1,307 tests while shard 5 ran 400.

### 2.5 Machine

- Apple M6, 12 cores, 16 GB memory. Load average 5.8 during the build lane
  with nine or more agent sessions active.
- Spotlight indexing is off on `/Volumes/Data`. `syspolicyd` used 6% CPU
  during the shards: macOS checks each newly linked executable when it first
  runs, and each gate links 272 new ones.
- The gate's target directory is persistent (`LANGSPAN_GATE_TARGET_DIR`), but
  each run builds in a new worktree path, so Cargo rebuilds every workspace
  crate (section 2.3).
- The internal disk has 19 GB free. A full test build writes 6.8 GB; one
  landing tonight failed on a full disk.

### 2.6 Where the time goes

Of B4's 17.4 min: test shards 49%, test build 35%, the other build-lane
steps (clippy, doc, policy, demonstration, frozen decisions) 12%, the rest
4%. Of tonight's 2.1 h median commit-to-trunk time, more than 85% was
waiting: in a lead's batch, behind a failed run, or for the push turn. Of
commit-to-`main`, the human merge wait (5 h 55 min) was 90%.

### 2.7 Findings

1. **The leftover-process check matches by path text.** `check.sh`'s
   `leftovers` fails the gate while any process's arguments contain the
   target directory. A peer agent's `du` naming that directory failed
   landing B3. Any agent sharing the machine can fail a landing this way.
   The check should look at descendants of the gate's own process group, not
   all processes.
2. **A merge-back runs the full gate and holds the push turn.** After B4,
   `promote --follow` merged `main` (release 0.49.1: version bump, golden
   stores, fixtures, protocol rows; 21 files) into `trunk`. The merged tree
   differs from `trunk`'s, so `src/landing/promote.rs` gated it as ADR 0054
   requires: 10.7 min, every landing waiting. The rule is right; the cost
   comes from re-running the whole suite for a change whose own tests already
   passed on the release pull request.
3. **The promotion follower stopped on a false alarm.** Its 06:04 run ended
   `previous_promotion_unknown` with the line green, and #1149 waited
   5 h 55 min for a hand merge.
4. **A base rerun costs a whole build.** It builds the base in its own
   checkout to run a few named tests: 5.5 min each time.
5. **Frozen core decisions builds in its own temporary target**: 12 to 29 s
   per run, cold every time.
6. **A ratchet that improved fails the gate.** `ratchets.py --check` refuses
   a shorter function until someone runs `--tighten`.
7. **Timing tests fail under the gate's own load** (#887 is closed, but its
   class failed four runs tonight). Retries 2 and the base comparison did not
   absorb them, because they failed on the combined tree and passed on the
   base.
8. **No flaky-test quarantine exists.** A test that fails under load blocks
   every landing until someone fixes it.
9. **`pgrep -f land-gate.sh` matches itself.** Waiters that use it (several
   agents' did) never see the gate end. Use `pgrep -f '^sh scripts/land-gat[e]'`.
10. **The gate log has no timestamps** and landing records keep no start
    time, so per-phase times must be pieced together from file times.

## 3. Hypotheses and the measurement that refutes each

| Hypothesis | Refuted if |
| --- | --- |
| H1: a stable checkout path makes the test build incremental | a one-line `src` change on a stable path still takes more than 60 s to build the tests |
| H2: most test-build time is linking 267 binaries | `--timings` shows codegen of the library dominating, not the test crates |
| H3: test selection by changed path cuts most landings' test time | fewer than half of single-worker landings touch only paths that select a strict subset |
| H4: timing failures come from oversubscription | the same tests fail with 1 test thread per core and no peer builds |
| H5: the full suite can run behind the push without escapes reaching `main` | a full run after landing finds a failure that the landing's selection missed more than once a week |

## 4. Design

Two tiers, one push turn, the same exact-tree rule.

### 4.1 Tier 1: the landing check, one to two minutes

Runs on exactly the combined tree, under the push turn, before the push.

1. **One gate worktree at a stable path** per workspace, under the gate's
   target directory's parent, updated with `git checkout --detach` and
   `git clean -ffdx` to exactly the combined commit. Only changed files get
   new modification times, so Cargo rebuilds only what changed. The tree
   checked is still exactly the tree pushed; `git status --porcelain` must be
   empty before the gate starts.
2. **Incremental build.** Keep incremental compilation on. Try
   `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, which CI already uses; it was
   not measured here.
3. **Changed-path test selection** by rules read from the base, not from
   the commits being landed. Path rules rather than symbol analysis:
   LangSpan's integration tests run the `langspan` binary as a child process,
   so a symbol-level graph cannot prove a test unaffected.
   - A change confined to one `tests/NAME.rs` (or `tests/NAME/`) selects that
     binary. Cargo needed 0.9 s to rebuild for one.
   - A change confined to documentation selects the binaries that read the
     repository at run time. Slice 7 makes that set enforced, not declared.
   - A change under `src/`, `crates/*/src/`, `build.rs`, `Cargo.*`,
     `rust-toolchain.toml`, `.config/`, `tests/support/` or the scripts tests
     run selects the `ci-fast` profile's tests (every unit test, both pure
     crates, wire formats, stored data, the CLI's golden output; 1,103 tests
     in 15 s per `.config/nextest.toml`) plus each binary named after a
     changed module. Tier 2 runs the full suite. This rule is the substance of D1.
   - Anything else selects every test.
4. **The per-file checks run on changed files only** where the check is per
   file: content check on changed Markdown and site files, fixed sleeps on
   changed tests, ratchets on changed sources. Format, clippy and doc stay
   whole-workspace but incremental.
5. **What moves out of Tier 1:** `cargo audit` and `cargo deny` run when
   `Cargo.lock` or `deny.toml` changes, and daily for new advisories
   (D2). The two-developer demonstration runs in Tier 2.

### 4.2 Tier 2: full verification, behind the push

1. A verifier, owned by the push-turn holder's workspace, runs the whole
   current gate (`scripts/land-gate.sh` as today) on the newest `trunk` tip,
   one run at a time. A run covers every landing since the last verified tip.
2. Its result is recorded as a check record for that exact tree (ADR 0007).
   That record is the base result a later landing's comparison reads, so no
   landing reruns its base (removes finding 4).
3. **On failure:** stop the line (as today) and bisect the landings since the
   last green tip with selection off. Revert the landing that broke it with a
   `revert` commit pushed through the gate, never a force push (D1).
4. **`langspan promote` opens or merges only a tip whose Tier 2 record
   passed.** `main` keeps today's guarantee.
5. Escapes are counted: a Tier 2 failure on a test that Tier 1 did not run is
   a selection escape, and each one is kept as evidence.

Properties to test in slice 6 (`invariants-and-concurrency`):

- *Safety:* `main` never receives a tree without a passing Tier 2 record for
  exactly that tree. `trunk` never receives a push without a passing Tier 1
  on exactly the pushed tree.
- *Liveness:* every `trunk` tip is covered by a Tier 2 run that starts within
  one run's time of its push, assuming the verifier runs.
- *Recovery:* a verifier killed mid-run leaves no record; the next run starts
  from the newest tip. A revert goes through the push turn and Tier 1 like
  any landing; it is never forced.
- The verifier does not hold the push turn while it runs, so landings
  continue during it.

### 4.3 Fewer test binaries

Move the 159 files in `tests/*.rs` (and the 100 or so in
`crates/langspan-core/tests/`) into a few harness binaries, each a `main.rs`
that declares the old files as modules. Nextest binary IDs and test names
change from `langspan::NAME test` to `langspan::it NAME::test`, so
`scripts/ci-test-times.tsv`, `.config/nextest.toml` filters,
`scripts/ci-fast-targets.sh` and every path that names a binary ID change
with it. A one-line `src/` change rebuilt and relinked 185 test crates
(1,752 unit-seconds, 69% of the 232 s build). One harness turns that into one
incremental crate and one link; the estimate, to be measured in slice 3, is
the library's 70 s plus 20 to 30 s.

### 4.4 Flaky tests

A test that fails, then passes on retry, in Tier 2 is recorded by
`scripts/flaky-tests.py`. After two such records in a week it is listed in a
quarantine file with a tracked issue; Tier 1 still runs it but does not fail
on it, and Tier 2 still reports it. A quarantined test leaves quarantine when
its issue closes or after 14 days, whichever is first, so quarantine cannot
grow without a signal (D5).

### 4.5 Small batches

Land each worker's commits as soon as they are committed. With Tier 1 at
about a minute, a batch exists only when landings arrive during one run.
One failing change then blocks only its own landing. `MAX_BATCH` and
bisection stay as they are.

### 4.6 Promotion without waiting

- The owner already chose automatic promotion: with `"promote": true`,
  `promote --follow` merges once the required checks pass. Tonight it
  stopped instead, with `previous_promotion_unknown` while the line was
  green, and nothing restarted it. Fix that stop and the four-hour limit's
  silent end (the follower stops; it should say so and a later landing should
  start it again). No decision needed.
- Do not repeat on GitHub what the gate proved on this tree: the required
  `Linux` check is a different platform and stays; the `macOS` full lane on
  the promotion pull request repeats Tier 2's macOS run on the same tree and
  is not required today. D4 keeps `Linux` before merge. Record the wait and
  the later Linux verdict for the observe-mode comparison in #1188.
- A merge-back whose only differences from the verified `trunk` tree are the
  release commit's files runs Tier 1 with those paths, and Tier 2 behind it,
  instead of a full gate under the push turn.

### 4.7 Options evaluated

| Option | Verdict | Why |
| --- | --- | --- |
| Stable gate worktree, incremental build | do (slice 3) | saves the roughly 90 `langspan-core` test crates and the dependency checks on every landing; a `src/` change still rebuilds 185 test crates (section 2.3a) |
| `line-tables-only` debug information | measure (slice 3) | CI already uses it; not measured locally |
| Fewer test binaries | do (slice 3) | 185 test crates rebuilt and relinked for a one-line `src/` change: 69% of the 232 s build |
| Split the `langspan` library | measure (slice 8) | its incremental rebuild alone took 70 s for one line; under 60 s for a `src/` landing needs this |
| Changed-path selection with Tier 2 behind | do (slice 6, D1) | the full suite cannot fit 60 s on this machine; Tier 1 runs a subset and Tier 2 runs the full suite |
| Symbol-level selection from LangSpan's graph | reject | tests drive the binary as a process; reachability through it is not in the graph, so the selection cannot be proven sound |
| sccache | reject | it caches whole crates; the workspace crates change on every landing and incremental compilation cannot use it |
| Reuse a nextest archive | reject | the gate already runs from build metadata in place; packing cost 20 min (ADR 0061) |
| Fast and slow test lanes | use Tier 2 for the slow lane | the `ci-fast` profile already selects 1,103 tests in 15 s; slow tests run in Tier 2, never skipped |
| Content checks on changed docs only | do (slice 5) | per-file checks need only changed files |
| Speculative gating of a queue (merge-queue style) | later | each speculative run costs a full core budget on a 12-core machine already oversubscribed |
| Move the full suite to CI after landing | partly (Tier 2 locally; D4 for GitHub) | GitHub's macOS shards ran 4 to 5 min each; a local Tier 2 keeps evidence for exactly the pushed tree |

## 5. Budget per phase

| Phase | Today | Target | How |
| --- | --- | --- | --- |
| Turn, fetch, combine, update the stable worktree | 7 s | 4 s | reuse one worktree |
| Content, fixed sleeps, ratchets on changed files | 3 s + overlapped | 2 s | changed files |
| Frozen core decisions | 12 to 29 s | 3 s | shared target directory |
| Format, policy, clippy (two passes), doc | about 100 s | 12 s | incremental on a stable path; policy on either input change and daily (D2) |
| Test build | 2.5 to 7 min | 10 s outside `src/`; about 90 s for a `src/` change | stable path, fewer binaries; library split for less |
| Selected tests | 5 to 8.5 min | 15 s | selection; slow tests run in Tier 2 |
| Push, close issues | under 15 s | 4 s | |
| **Total** | **10.7 to 17.4 min** | **about 50 s outside `src/`; about 2 min 10 s for a `src/` change** | |

Since 1 December, 156 of 274 commits on `trunk` (57%) touched nothing under
`src/` or `crates/*/src/`; those landings fit in 60 s. A `src/` landing
needs about 2 min until the library's own 70 s incremental rebuild shrinks
(slice 8). Both need D1: the full suite cannot fit either budget.

## 6. Guarantees

**Kept:**
- The push turn: one holder per workspace and target, renewed, bounded.
- The exact-tree rule: Tier 1 checks exactly the commit pushed.
- No forced push. A revert is a new commit through the gate.
- Stop the line while the integration branch is red.
- `main` receives only a tree whose full suite and required checks passed.
- The gate is read from the integration branch, as #1153 decides; the
  selection rules and the quarantine file are read from the base, never from
  the commits being landed.
- Strict failures: a selected failure outside the D5 quarantine refuses the landing.

**Owner decisions, 4 December 2026**

- **D1. The full suite moves from before the push to `trunk` to before
  promotion to `main`.** `trunk` may briefly hold a tree whose full suite
  fails; Tier 2 finds it, stops the line and reverts the landing through the
  gate. Tier 1 checks the exact combined tree. Require full evidence for the
  exact tree before opening or merging a promotion (#1184).
- **D2. Advisories and dependency policy run on `Cargo.lock` or `deny.toml`
  changes and daily** (#1183). The daily run also covers days without a landing.
- **D4. Keep GitHub's `Linux` check required before a promotion merges.**
  Observe the after-merge alternative. For each eligible promotion record when
  it could have merged without `Linux` and whether Linux later disagreed.
  Revisit when the wait is material and Linux-only failures fit a budget the
  owner sets for a narrow, reversible class of change. Two merge-group commits,
  `4749e46` and `e391b19`, passed the macOS build and shards but failed Linux.
  [Owner decision on #1188](https://github.com/Langspan/LangSpan.dev/issues/1188#issuecomment-7416155362)
- **D5. Quarantine.** A test that is flaky under load stops blocking Tier 1
  for at most 14 days while its issue is open; Tier 2 still runs and reports
  it (#1184). An inherited failure outside quarantine still holds the push.
  Use the exact base's full record for diagnosis (#1180).
- **Base policy (#1153).** Read the gate script, delegated selection rules,
  quarantine list and full verifier command from the fetched base. Apply them
  to the combined tree. A new policy first governs the next landing.

D3 in earlier drafts (automatic promotion) is not needed: the owner chose it
already (`"promote": true`, `promote --follow` merges when checks pass).

## 7. Slices

Each slice ships alone, with acceptance criteria frozen before it starts and
before-and-after numbers from five runs on this machine (median and range,
load average recorded, failed runs kept). The first three are ranked by
measured gain and need no owner decision.

1. **The promotion follower never stops silently** (ranked first: about
   6 h off commit-to-`main`). Fix the `previous_promotion_unknown` stop that
   left #1149 green for 5 h 55 min; report and restart after the four-hour
   limit; start a follower from each landing when none runs.
   *Acceptance:* a real-git and fake-`gh` test where the previous promotion
   cannot be read keeps following and merges the green pull request; a test
   where the follower reaches its limit prints why and a later landing
   restarts it. *Measured step:* time from the required check passing to the
   merge, from 5 h 55 min to under 2 min.
2. **Fail only for defects** (ranked second: gate runs per landing from 4.7
   toward 2, about 2 h of gate time on a night like this one).
   - The leftover check looks at processes the gate started (its process
     group and their descendants), not at path text (finding 1).
   - The gate reports an "improved" ratchet with its `--tighten` line and
     passes (finding 6); a ratchet that grew still fails.
   - A landing's base result comes from the last full run's check record for
     that exact base tree when one exists, so no base build (finding 4).
   - Frozen core decisions builds in the gate's target (finding 5).
   - Each gate step prints its start time (finding 10).
   *Acceptance:* a test starts a process naming the gate's target directory
   from outside the gate and the gate passes, while a process the gate left
   behind still fails it; a gate with an improved ratchet passes and prints
   the command; a second failing landing on the same base runs no base
   build. *Measured step:* base rerun from 5.5 min to under 5 s; refusals by
   class over a week.
3. **Build less per landing** (ranked third: test build from 6 to 7 min
   toward 2 min). One gate worktree per workspace and target at a stable
   path, cleaned to exactly the commit, and the `langspan` integration tests
   in one harness binary (section 4.3). Profile the 40 to 55 s nextest
   overhead seen around a fresh build; try `line-tables-only`.
   *Acceptance:* `tests/land/landing.rs` shows two landings in a row use the same
   path and that an untracked file left in the worktree is removed before
   the gate runs; `scripts/test-integrity.py counts` gives the same test
   count before and after the harness move, with names changed only in their
   binary prefix. *Measured step:* a one-line `src/` change's test build from
   232 s (same path) and 6 to 7 min (gate) to about 100 s.
4. **Local shard balance and a thread cap.** Partition by locally measured
   times; cap test threads at the core count (today 18 on 12 cores).
   *Acceptance:* over five gates, six shards end within 15% of each other
   with the same test count; with nine agents running, five consecutive gates
   show none of section 2.2's timing failures (#887's acceptance).
5. **Changed-file fast checks** (D2 for advisories). *Acceptance:* a
   docs-only landing runs the content check on its changed files; a planted
   broken link in a changed file fails it.
6. **Tier 1 selection and Tier 2 verifier** (D1, D5). *Acceptance:* a
   real-git test lands a change whose unselected test fails; Tier 2 reports
   it, stops the line, lands a revert through the gate, and `promote` refuses
   the failing tip. A second test shows the escape is counted. *Measured
   step:* five landings outside `src/` under 60 s each.
7. **Enforced read sets for documentation tests** under a macOS sandbox
   profile, so a docs-only selection is sound by enforcement. *Acceptance:* a
   test that reads an undeclared repository file fails under the sandbox.
8. **Split the `langspan` library** so a one-line change rebuilds less than
   70 s. Measure first with `--timings`; follow
   [software architecture](../../.agents/skills/software-architecture/SKILL.md).
9. **Merge-back through Tier 1** (D1). *Acceptance:* a release merge-back
   runs Tier 1 with the release's paths and does not hold the push turn for
   a full suite.
10. **Promotion checks** (D4). *Acceptance:* a promotion whose Tier 2 record
    and `Linux` check pass merges without waiting for macOS; one whose head
    moved does not.

## 8. Risks

- **Selection escapes reach `trunk`.** Mitigated by Tier 2, stop the line and
  automatic revert; measured as escapes per week. If escapes exceed one a
  week, widen the rules.
- **A stable worktree carries state between runs.** An untracked file or a
  build product inside the tree could change a result. `git clean -ffdx` and
  a check that `git status --porcelain` is empty before the gate prevent it;
  the target directory stays outside the tree.
- **Incremental compilation bugs.** Rare, but they exist. Tier 2 builds the
  same way; a weekly clean build of the gate target catches drift.
- **Quarantine as a dumping ground.** Bounded at 14 days and tied to an issue.
- **Tier 2 falls behind** when landings arrive faster than one full run
  (10.7 to 17.4 min today). It batches every landing since the last verified
  tip, so it never queues more than one run; promotion waits for it.
- **Single samples.** Each build measurement in section 2.3a is one run on a
  loaded machine. Slice 3 repeats them five times before relying on them.
- **The gate runs from the base branch (#1153).** Selection rules, the
  quarantine file and the Tier 2 verifier's command are read from the base
  like the gate, so a landing cannot narrow its own checks.
- **Moving tests between binaries changes names** that CI history, flaky
  records and filters use. Slice 3 changes them in one
  commit.
- **Measurements on a shared machine are noisy.** Each slice reports five
  runs, median and range, with the load average.

## 9. How to reproduce

- Gate phases: `grep -nE "Finished|land-gate:"
  ~/.local/state/langspan/land-gate-lsd-shared.log` and the process start
  times (`ps -o lstart`) of `langspan land` and `sh scripts/land-gate.sh`.
- Shards: each shard log's `Starting` and `Summary` lines; test-seconds are
  the sum of the `PASS [ N s]` durations.
- Landings: the `done/` records' file times and the staging land logs.
- GitHub: `gh pr view 1149 --json statusCheckRollup` and
  `gh run list --json workflowName,event,createdAt,updatedAt`.
- Commit to `trunk`: author time of each non-merge commit against its
  landing's time, from `git log` on `origin/trunk`.
- Builds: export `origin/trunk` with `git archive | tar -xm` into a
  directory of your own. The `-m` gives files the current time, as a new
  worktree does: without it Cargo judged a changed tree fresh by modification
  time, so that sample was discarded. Set `CARGO_TARGET_DIR` to a directory of your own, and time
  `cargo test --workspace --locked --no-run --timings`. The unit table is
  `UNIT_DATA` in `target/cargo-timings/cargo-timing.html`.

Never name the gate's target directory in a command while a gate may run:
the leftover check fails the gate (finding 1).
