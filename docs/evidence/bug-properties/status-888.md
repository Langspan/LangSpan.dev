# A failed scan must not erase default status

Issue #888 reported a long-lived coordinator that returned response_too_large for both text and JSON status. The historical integration fixture is tests/status_history.rs at 54a62dd2. It makes the live view exceed a real wire frame and checks both CLI forms. The original deployment database is outside the shared test corpus.

The broken parent 6b05e507 did not trim scan diagnostics and retained the workspaces they referenced. The child 54a62dd2 adds scan_failures to the trim order, removes the corresponding retention of workspace roots, and has doctor request the omitted diagnoses back. A later doctor change ccda7fd7 adjusted restoration of required fields. The generalized test below concerns default status and selective restoration. The daemon's response framing and doctor's downstream display still need the integration checks.

The test registers normal workspaces, records actual failed scan observations, gets the normal view, and asks it to fit a caller's byte budget. At or above the tested minimum the view must fit. A scan diagnostic must either be present in full or be named as omitted and recoverable on request. Asking to restore no fields must leave it omitted. Asking for scan_failures must restore exactly the original map and clear that omission.

For this fixed family of ASCII inputs, prefixes containing up to 152 failed workspaces fit on the broken parent. The 153rd left a 49,206-byte state/summary pair against a 49,152-byte limit. Each diagnostic contains 200 normal ASCII characters. The generated check also shrank a case to six diagnostics of 35 four-byte characters at a synthetic 1,024-byte budget. Both concrete cases are retained. The production wire envelope has a separate limit. These smaller budgets exercise trimming boundaries.

One seeded proptest run covers 128 cases with 0–32 workspaces, 1–200 ASCII or Unicode characters and budgets between 1,024 and 16,383 bytes or 49,152 bytes. Along with the two concrete cases, all three tests failed on 6b05e507 and passed on 54a62dd2 and the status simplification. Reversing the original status.rs source patch on 54a62dd2 made all three fail again. The original source was restored and compared with Git afterwards. This is a safety property of a finite immutable status view. It makes no progress or fairness assumption and proves no universal byte bound for other state shapes.

Run on the two revisions in independent worktrees and target directories. Copy the same crates/langspan-core/tests/core/scan_projection.rs to crates/langspan-core/tests/scan_projection.rs in each. The seed fixes the generated cases.

```sh
PROPTEST_RNG_SEED=888 cargo test --locked -p langspan-core --test scan_projection
cargo test --locked --test status_history status_answers_when_the_live_view_alone_is_larger_than_a_frame
```

On 54a62dd2, a targeted cargo-mutants run selected four changes to restore_status. The generated property alone caught all four. It detected removing restoration entirely, changing the requested-and-omitted condition to OR, reversing the omitted-name comparison, and retaining the wrong omitted name after restoration. There were no survivors in this selection. Run in a disposable historical worktree containing the oracle.

```sh
PROPTEST_RNG_SEED=888 cargo mutants --in-place -p langspan-core \
  -f crates/langspan-core/src/status.rs -F 'in restore_status|replace restore_status' \
  --test-package langspan-core --cargo-test-arg=--test --cargo-test-arg=scan_projection \
  --timeout 90 -- status_fits_and_each_scan_diagnostic_is_present_or_recoverable
```
