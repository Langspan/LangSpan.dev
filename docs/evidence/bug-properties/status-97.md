# Default status after completed admissions

Issue #97 reported four agents and hundreds of edits. The original database was not attached to the report. One completed admission reproduces the incorrect listing. The parent `fb4a60ac` returned a clone of the entire state from `Command::Status`. Its child `a7e21f69` split the open admissions from the closed counts. The independent rule reads the wire-shaped outcome of the public decision function. It derives the expected keys and per-owner counts from the input descriptions.

On the parent, the one-admission case expected an empty list and received `lease-0`. On the fixed child, the same case and the mixed-owner example both passed. Reintroducing `state.clone()` as the returned view on the fixed child made both fail again. The introduced change kept the fixed summary implementation and restored the original incorrect listing.

## Run the same examples on either side

From the baseline worktree, set `TREE` to an isolated checkout of the parent or fixed child. Set `CARGO_TARGET_DIR` and `TMPDIR` to disposable build locations. The following adds only a test harness to that historical checkout:

```sh
mkdir -p "$TREE/crates/langspan-core/tests/support"
cp crates/langspan-core/tests/support/status_projection.rs "$TREE/crates/langspan-core/tests/support/"
echo '#[path = "support/status_projection.rs"] mod status_projection;' > "$TREE/crates/langspan-core/tests/status_projection.rs"
cargo test --locked --manifest-path "$TREE/Cargo.toml" -p langspan-core --test status_projection
```

On the baseline with the new verification code, run:

```sh
PROPTEST_RNG_SEED=761 PROPTEST_CASES=256 cargo test --locked -p langspan-core --test core status::
```

The exhaustive check covers 585 ordered inputs of length zero through three, with two owners and the four dispositions. The generated check covers up to 64 distinct admissions and eight owners per case. Both require the default read to emit zero events, to list exactly the active lease IDs and to count completed, expired and invalidated leases once per owner. The mixed example exercises all dispositions, both owners and the empty projection. The clock, generation and paths are fixed. The rule concerns the decision before frame trimming. No scheduling or fairness assumption enters this read of immutable in-memory state. The rows are projections, not evidence that the fixture executed every lifecycle transition.

The original deployment failure involved the transport. `tests/coordinator/status_history.rs` exercises default status and paged history using a real coordinator and 10,000 completed admissions. A property about closed counts alone cannot show that a large active view fits a frame, a cursor advances, or a restarted coordinator reads a durable record.

At `b65d3f87` the full gate passed both the 10,000-admission history test and the oversized-live-view test. The verified gate was `lsh1-check-de07a733dfc0530342d8f1183f4c2c5d`. The generated projection check alone caught all three targeted cargo-mutants changes: negating the active-status comparison, subtracting each closed admission, and multiplying the count. No mutant in this selection survived. No other mutation is covered by that result.

```sh
PROPTEST_RNG_SEED=761 PROPTEST_CASES=256 cargo mutants -p langspan-core -j 1 \
  -f crates/langspan-core/src/status.rs -F 'status.rs:(151|158):' --timeout 90 \
  --test-package langspan-core --cargo-test-arg=--test --cargo-test-arg=status \
  -- default_status_projects_open_admissions_and_counts_closed_ones
```

## Scope of the projection rule

There is also a source-level induction for the projection at `b65d3f87`, in `crates/langspan-core/src/status.rs` lines 147–160. After any prefix of the immutable lease map, the open map has exactly the active keys in that prefix and the count for each owner equals its number of closed entries. Both maps start empty. Each source key occurs once. For an active entry, insertion under that key preserves every earlier key and every count. For each other disposition, the implementation increments only that owner's count and leaves every key alone. The result follows at the end of the finite map. This argument assumes successful allocation and per-owner counts representable in a u64. It imposes no bound on sequence length beyond those representation limits. It is a manual proof about the pinned loop, with no machine-checked proof claimed.

Default wire replies can later shed parts of a large view. Admission enforcement and any later write occur outside this projection. Actual restart and expiry are reachable in the store integration tests `restart_retains_history_and_intent_but_never_revives_a_grant` and `expiry_is_durable_and_retry_keeps_the_original_outcome`. Both passed in the same gate. The 585-input check and the generated cases remain bounded evidence.
