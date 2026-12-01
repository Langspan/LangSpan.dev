# Keep active admissions visible when their records fit

Issue #687 reported a user-visible frame error with roughly ten agents sharing a checkout. Its fix 689dc81520754cca903d0feb6994615233b14475 gives briefing bookkeeping and unreferenced workspaces lower priority than held work. The parent is a5f6aaeba103023dec625254779d605ee0dfec76. This bug predates the separate scan-diagnostic failure in #888.

The oracle constructs the required live records first and measures their serialized size. It allows room for the omission labels. It then adds historical workspaces and briefing signatures. Given this family, every holder, admission and referenced workspace must survive. The resulting view and summary must fit the budget. Explicitly restoring the omitted workspaces and briefing signatures must reproduce the original values.

The seeded property exercises 1–8 holders, 0–64 signatures per holder, 0–160 historical workspaces and either the production 49,152-byte budget or the live-record size plus 64 bytes. It runs 128 cases on an immutable in-memory state. It does not construct the writes that originally produced every signature. A real coordinator is covered by the existing socket test below. No scheduling assumption enters the core property.

One holder and one old checkout, with zero signatures, was proptest's minimized case at the smaller budget. One holder with one signature and zero old checkouts independently exposes the priority error. Empty history fits. A third concrete case uses ten holders, one hundred signatures each and three hundred old workspaces at the production budget.

All four tests failed on the parent. All four passed on the fixed revision and the current status simplification. Reversing the exact production status.rs change on the fixed revision made all four fail again. The parent file's Git blob matched after reversal. The fixed source was restored before the mutation run. The generated property alone detected all three selected mutations that replaced the referenced workspace set with an empty or unrelated set.

Run these from separate worktrees of the two revisions. Copy the same tests/status/holding.rs module under crates/langspan-core and append its module declaration to that crate's tests/status.rs. Both historical status test files have the same base, lease, session and size helpers the module uses.

```sh
PROPTEST_RNG_SEED=687 cargo test --locked -p langspan-core --test status holding::
PROPTEST_RNG_SEED=687 cargo mutants --in-place -p langspan-core \
  -f crates/langspan-core/src/status.rs -F 'replace referenced_workspaces -> BTreeSet' \
  --test-package langspan-core --cargo-test-arg=--test --cargo-test-arg=status \
  --timeout 90 -- history_never_displaces_holders_that_fit
cargo test --locked --test status_history sixteen_sessions_in_one_checkout_beside_many_old_worktrees_get_a_status
```

The socket test passed on the pinned baseline in full gate lsh1-check-de07a733dfc0530342d8f1183f4c2c5d. A projection example alone cannot establish transport behavior or that an admission can authorize a later write.
