# Landing and shared commits

On 22 December 2026, 22 properties passed on macOS against `28a929e3` with
these tests added. The 35 issues below include seven from the earlier
inventory. The case counts exclude replayed seeds.

```sh
PROPTEST_RNG_SEED=921 cargo test --locked -j 3 -p langspan --lib --bin langspan -- landing_properties:: a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces
```

I injected the faults below in a disposable worktree, with seed 921 and
shrinking disabled. The first batch failed 20 of 22 tests. The second ran
seven commit-planning tests and failed three (#99, #685 and #688).
The named-file property failed for different reasons in the two batches.
For #685 it reported `assertion failed: p.staged.is_empty()`.
After I removed the faults, the integrity check counted 22 passes in two
summaries. The CLI property runs in the binary test target.

Two initial mutations survived. Returning the latest log path still wrote
through a hard link to the correct archive. Ignoring one version comparison
still left another check against committed history. The table names the
stronger mutations that failed. For rows marked **Needs a process**, the
mutation checks only the named decision. The integration test covers the
remaining sequence and was outside this run.

| Bug | Fix | Property the bug violated | Status | Test, or why none |
| --- | --- | --- | --- | --- |
| #3 | 135cfdf6 | An inconclusive check identifies the untracked files and tells the caller how to rerun it. | Property test | `changed_files_have_a_cause_and_recovery`. Clear `next`. 16 cases. |
| #4 | 135cfdf6 | A failed Git step keeps Git’s diagnostic, including the affected path. | Property test | `git_failures_include_the_diagnostic`. Drop stderr from the error. 8 cases. |
| #99 | 75ecd1f5 | An unknown write elsewhere in a file leaves an accounted hunk with its writer. | Property test | `unknown_peer_edits_do_not_hide_accounted_lines`. Give the accounted hunk to the unknown writer. 8 cases. |
| #101 | 75ecd1f5, bb75626f | An overlapping formatter preserves the creator’s line credit. | Covered | `a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces` loses credit when an overlap discards a known author. `a_file_a_session_creates_stays_its_own_when_its_formatter_overlaps_another_edit` covers the host sequence. 128 cases. |
| #685 | 5b1fd7c1 | Naming a file cannot claim its unowned hunks when it also has a peer’s lines. | Property test | `named_and_unnamed_plans_select_only_my_hunks`. Skip the refusal when a named file has foreign claims. 8 cases. |
| #688 | bf663f74 | A disputed hunk leaves the session’s separate hunk available. | Property test | `ambiguous_hunks_leave_other_hunks_available`. Skip staging when any hunk was refused. 8 cases. |
| #737 | b33f3891 | Removing substantial lines identifies exactly the live peer writers for that path, once per hunk. | Property test | `removals_name_only_peers_whose_substantial_lines_disappear`. Ignore all removed lines. The input supplies the live peer set. 64 cases. |
| #921 | c65f0e8c | Reconciliation stages the committed file and preserves unrelated staged content. | Property test | `index_reconciliation_keeps_unrelated_staging`. Skip the final index update. The hash names the published tree with this fix. 8 cases. |
| #1048 | 74c48dee | A replacement merge needs every required check to pass before it can release the hold. | Property test | `only_complete_green_required_checks_can_release_a_hold`. Accept missing, pending or failed checks. `merged_promotion_reopens_its_exact_head_and_runs_the_deferred_gate` covers release through the coordinator. 64 cases. |
| #1054 | e5ed3503 | — | None | A yanked dependency required a lockfile update. |
| #1060 | — | — | None | The Windows fixture assumed LF after checkout. The owner closed it without a product change. |
| #1174 | b8ceef5a | — | None | The CI process sweep counted unrelated shells. `check_sh_ignores_a_process_it_did_not_start_that_names_the_target_directory` checks the script. |
| #1175 | 6745ae4b | — | None | A documentation test misread a percentage as a tool count. |
| #1176 | e16879db | An adoption command identifies the live caller. Quoted examples cannot identify an adopter. | Needs a process | `only_executed_adoptions_identify_the_adopter` catches matching quoted text by substring. Resuming a host session through a coordinator restart needs `resumed_subagent_commits_with_adopt_after_daemon_restart`. 8 cases. |
| #1177 | d5896f2c | A named file with separable edits stages only the reviewer’s hunks. | Property test | `named_and_unnamed_plans_select_only_my_hunks`. Apply the whole-file refusal to separable named edits. 8 cases. |
| #1178 | a6306355, 638506c5 | A follower recognizes a merged squash and reuses the exact tree’s check. | Needs a process | `reachable_squash_places_an_unreachable_promotion` catches ignoring a reachable squash commit. Gate reuse reads coordinator receipts and runs a command in `a_merge_back_reuses_the_gates_passed_or_failed_record_for_exactly_its_tree_issue_1178`. 8 cases. |
| #1192 | 14816377 | When a squash has yet to sync, merge back from the promoted ancestor. | Property test | `sync_uses_the_promoted_ancestor`. Require the promoted ancestor to equal Git’s older merge base. 8 cases. |
| #1202 | 8716bafe | Unknown extension keys preserve the gate and cannot override the required release. | Property test | `future_keys_preserve_the_gate_but_cannot_bypass_requires`. Reject every unknown key. 16 cases. |
| #1208 | 3756c6f7 | An upstream notice retains only paths with differing content. | Property test | `equivalent_paths_are_silent`. Keep unchanged paths after a successful diff. 64 cases. |
| #1250 | f4bc0acf | Each receipt resolves to its original log after later runs of the same tree. | Property test | `receipts_keep_each_runs_output`. Write subsequent runs through the existing latest link. 16 cases. |
| #1281 | 44b275dc | A reviewed linear range includes every verified producer commit in order. | Property test | `review_includes_every_producer_commit_in_order`. Return only the reviewed tip. 8 cases. |
| #1283 | 039a5917 | Retries preserve prior receipts and concurrent submissions serialize fetches. | Needs a process | `retries_never_reuse_a_receipt_directory` catches dropping the attempt number. Recovery and fetch contention require supervised owners in `resubmitting_failed_ids_preserves_the_first_receipt` and `simultaneous_submissions_land_without_a_fetch_error`. 32 cases. |
| #1293 | 3fba9137, dbe0eead, f6a5f980 | — | None | The landing test reused temporary directories and raced fixture cleanup. |
| #1328 | 41b1f0e1, c7dc5f72 | — | None | The release workflow patches an external generator. `tests/ci_workflows/release-references.cjs` checks the rendered directives. |
| #1337 | d91b9588 | Repeated message flags join paragraphs in input order. | Property test | `repeated_messages_preserve_paragraph_order`. Reject duplicate message options. 64 cases. |
| #1343 | 8b5a7034 | — | None | The lost-reply fixture assumed which actor opened the pull request. |
| #1353 | — | — | None | The owner retained the documented ADR 0011 behavior. |
| #1361 | 62ac0612 | A failure before the first gate step cannot become a cached test verdict. | Needs a process | `preflight_failure_is_distinct_from_a_started_step` catches treating a preflight diagnostic as a started step. Reuse needs the coordinator and executable gate in `a_merge_back_gate_that_could_not_start_its_tool_runs_again_once_it_can_issue_1361`. 16 cases. |
| #1363 | e2e5b1f2 | — | None | The CI content scan switched to committed blobs to exclude worktree metadata. |
| #1364 | 84145dfb | Each post-proof Git step receives its own deadline. | Property test | `each_step_gets_its_own_budget`. Pass an exhausted deadline to the step. `slow_local_proof_outlasting_budget_still_pushes_and_opens_after_closing_stale_pr` covers the long proof. 16 cases. |
| #1379 | 36656f3f | A timeout reports at most the budget available to the GitHub call. | Property test | `github_timeouts_report_the_available_budget`. Report a fixed 20 seconds. This property runs on Unix. 16 cases. |
| #1476 | 5a59068f | — | None | A slow build fixture needed a longer nextest timeout. |
| #1479 | ac92cef9 | — | None | The nightly fuzz workflow and fuzz target import needed repair. |
| #1481 | 1633280e | — | None | The release workflow no longer queues that pull request. |
| #1773 | a77722f3 | A peer’s whole-file version already in `HEAD` cannot block a later whole-file write. | Property test | `head_versions_no_longer_compete_with_later_whole_file_writes`. Ignore the `HEAD` baseline in attribution. This checks ownership only, excluding idle-session expiry. 8 cases. |
