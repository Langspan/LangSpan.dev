# Fixed core bugs and the properties they violated

Bugs in the coordinator, store, source index, remote and text code, read at
`28a929e3`. The columns and statuses are those of
[the main table](README.md#what-the-status-column-means). The last seven rows
were "Needs a process" in the main table; all but #581 now have a generated test.

**How each test was shown to fail.** Each fix was undone by hand, one place at a time in its module,
and the tests were rerun with seed 921 (`PROPTEST_RNG_SEED=921`), then the source was
restored. The row names what was undone, then the number of cases. Each test
failed for the intended reason and passes with the fix in place:

- First batch, 15 faults in 15 files: 18 tests ran, 15 failed. The 3 that passed
  are not aimed at any of those faults.
- Second batch, 3 faults, for #775, #1310 and #1378: 5 tests ran, 4 failed.
- Third batch, 2 faults, for #1378 and #1382: 4 tests ran, 2 failed.
- No fault: 18 tests ran, none failed.

The two tests of #1378 are seeded simulations: each runs a fixed list of 24
seeds, not proptest cases.

Run the tests of these rows with
`PROPTEST_RNG_SEED=921 cargo nextest run --locked --workspace --lib --test properties -E 'test(core_properties::) | test(core_area::) | test(a_refused_event_leaves_the_state_unchanged) | test(a_refused_reservation_leaves_the_counters_unchanged) | test(slow_probe_never_stalls_owner_and_stale_batch_never_wins) | test(owner_steps_never_block_on_probes_and_stop_for_the_logged_reason)'`.

| Bug | Fix | Property the bug violated | Status | Test, or why none |
| --- | --- | --- | --- | --- |
| #244 | b98727f6 | A wait that ends with an unreadable answer is one stale refusal. | Property test | `core_area::a_wait_that_ends_unreadable_is_one_stale_refusal`. Don't refuse a wait that ends unreadable. 128 cases. |
| #775 | 68455d70 | A refused event or reservation leaves the state and its counters as they were. | Covered | Existing tests in `crates/langspan-core/tests/core/properties.rs`: `a_refused_event_leaves_the_state_unchanged` and `a_refused_reservation_leaves_the_counters_unchanged`. The first fails when a landing's line is created before its check; the second, which tries every small case, fails when a counter is. |
| #829 | 9e4c4b79 | Coverage counts only the files a scan of this run found indexed. | Property test | `graph::core_properties::coverage_counts_only_files_a_scan_of_this_run_found_indexed`. Never report a scan as running. 24 cases. |
| #845 | c7b08af9 | — | None | A benchmark's stand-in waited out its time limit. |
| #944 | — | — | None | Closed as a duplicate of #883, which was closed as not planned. No fix landed. By reading only, a later prompt still replaces the summary that names a session's issue. |
| #997 | PR #995 | — | None | A release compatibility test expected the wrong thing of a new client. Shipped behavior didn't change. |
| #1247 | cd0c549a | A slow Git read never keeps the state owner from renewing a lease. | Needs a process | A coordinator and a Git that outlasts its deadline. `slow_reads::admission_and_land_renew_while_git_reads_exceed_their_deadlines`. |
| #1287 | 63808571 | — | None | A test's own timing: its wait for the coordinator had no bound. |
| #1292 | a67dcc98 | — | None | A benchmark's stand-in edited before its admission was confirmed. |
| #1307 | 460985dd | A teammate's publication is shown only when this run saw it rise. | Property test | `git::remote::core_properties::a_publication_is_shown_only_on_a_rise_watched_in_this_run`. Show a publication on its first read. 256 cases. |
| #1308 | b4debadb | A publication covers every worktree of its repository. | Property test | `core_area::a_publication_covers_every_worktree_of_its_repository`. Don't record a session's reported writes. 128 cases. |
| #1309 | e3d4ca05 | Following the owner-grant refusal once lets the command through. | Property test | `daemon::connection::core_properties::following_the_owner_grant_refusal_once_lets_the_command_through`. Give the general message for a file others can read. 64 cases. |
| #1310 | d2db7c96 | A stale lock on a tracking ref is named, and stops no later fetch. | Property test | `git::ref_lock::core_properties::a_stale_lock_on_a_tracking_ref_is_named_and_stops_no_later_fetch`. Don't look for the lock behind a failed fetch; separately, never remove an old one. 5 cases. |
| #1345 | f765f90e | — | None | Test fixture directories collided between test processes. |
| #1352 | 3f36bbae, 2e76ef3b | A retry whose stored receipt can't be read repeats no effect. | Property test | `core_area::a_retry_with_an_unreadable_receipt_repeats_no_effect`. Don't settle the retry from the event log. 16 cases. |
| #1357 | — | — | None | Closed as a duplicate of #1310: the old test, run from a branch without that fix. |
| #1362 | — | — | None | Closed as not planned: one failure of a test, not reproduced. |
| #1378 | 183c3988, 157988a4, 55853804, dfffa460, a746b5ee | The state owner never waits for a liveness probe, and a stale batch never wins. | Covered | Existing seeded simulations: `slow_probe_never_stalls_owner_and_stale_batch_never_wins` and `owner_steps_never_block_on_probes_and_stop_for_the_logged_reason`. Both fail when a request's probe runs on the owner's thread; the first also fails when a batch is recorded without checking for newer evidence. Neither covers the fixes to stopping a child process (55853804, a746b5ee) or to repeated warnings (dfffa460). |
| #1381 | 80108df5 | Writers that interleave never tear a log record. | Property test | `text::log_line::core_properties::interleaved_writers_never_tear_a_record`. Write the record with `writeln!`. 128 cases. |
| #1382 | afeb8f88, 01b9f891 | The same property as #1381, for the other log writers. | Covered | `interleaved_writers_never_tear_a_record`, as for #1381, tests the shared writer. It can't see a caller that goes around that writer: with one converted call put back to `eprintln!`, it passed and `no_ratchet_grows_past_its_baseline` failed, naming the line. |
| #1401 | 742e829d | — | None | A test's own timing: it read a report window on the wrong clock. |
| #1406 | 3e2efd80 | — | None | A demo script waited for something #1307 had stopped showing. |
| #146 | 3bb8a30e | A workspace where a session prompts is scanned within a bound that doesn't depend on how many are registered. | Property test | `daemon::unix::core_properties::a_prompted_workspace_is_scanned_within_a_bound_among_many`. Drop a request for a workspace scanned moments ago. 12 cases. |
| #205 | 230c7b40 | The coordinator's socket is absent or owner-only at every moment. | Property test | `daemon::endpoint::core_properties::a_client_never_sees_the_socket_wider_than_its_owner`. Bind the socket under its own name, then narrow its mode. 32 cases. |
| #333 | ee0947ac | A store written by a newer build is refused by name. | Property test | `core_area::a_newer_builds_unreadable_store_is_refused_by_name`. Don't name the newer build. 16 cases. |
| #581 | da95edcc | An admission's latency doesn't grow with a concurrent report. | Needs a process | A coordinator with a large store and a report running. The fix's separate report reader has an example test: `a_report_reader_after_a_compaction_reads_the_owners_report` in `tests/coordinator/retention.rs`. |
| #700 | 2509f52c | Chaining events in batches gives the digests of one fold. | Property test | `store::chain::core_properties::chaining_in_batches_gives_the_digests_of_one_fold`. Chain every waiting row in one step. 12 cases. |
| #706 | d8261d7f | Removed workspaces leave no row and no free space in the index. | Property test | `graph::core_properties::removed_workspaces_leave_no_row_and_no_free_space`. Delete no rows of a removed workspace. 24 cases. |
| #726 | 9fe2f74b | A root that is gone gives its workspace only to its own repository. | Property test | `daemon::prepare::core_properties::only_a_gone_roots_own_repository_takes_its_workspace_over`. Never take a gone root for gone. 8 cases. |
