# Hosts, hooks and briefings

On 22 December 2026, 81 property tests ran on macOS against `28a929e3` with
these tests added: 80 passed and one failed. The failure is a bug that is still
in the product, described below. Of the 32 issues, 21 have a property test and
11 have no property to test.

```sh
PROPTEST_RNG_SEED=1472 cargo nextest run --locked --no-fail-fast -p langspan --lib --bin langspan --test properties -E 'test(/(^|::)properties::/) | binary(properties)'
```

Seeds 1 to 6 gave the same result. No test took more than two seconds, except
in two runs while other work held the load average above 30: every test still
gave the same result, and the slowest took nine seconds.

## The runs with the fixes undone

I undid the fixes by hand, in five batches with seed 1472, and restored the
source after each. The first two batches ran 74 tests, before those of #1316,
#1336, #1451 and #1472 were added. The others ran all 81.

| Batch | Fixes undone | Failed | Which |
| --- | --- | --- | --- |
| 1 | #107, #130, #194, #288, #719, #898 with #957, #1005, #1294, #1335, #1408 | 11 | The ten tests of those bugs, and the open bug's. |
| 2 | #170, #614, #958, #1015, #1333, #1402; also the faults for #941 and the session lookup | 8 | The six tests of those bugs and the two for the faults. The open bug's test passed, as this batch disables the lookup it is in. |
| 3 | #1316 (b1e2c960), #1451 | 5 | The tests of those bugs, the open bug's, and two more that the older command reader also fails. |
| 4 | #1316 (53b63d91), #1336 (the `sed` rule), #1472 | 5 | The four tests of those bugs, and the open bug's. |
| 5 | #1336 (the underscore rule) | 3 | Its test, the open bug's, and the piped half of #1472's. |

I read each failure to check that it was for the intended reason. In an earlier
run the #1015 test failed because its own confirmation step returned an error.
I corrected the test, and it now fails because the signature is never offered
again after a lost reply.

## A bug these tests found

`hook::properties::no_other_host_sessions_id_is_found` failed in the runs above.
Ending a host session looked for its sessions in other repositories by the prefix
`HOST.w` (`sessions_of_host` in `src/hook/workspace.rs`). A subagent's session
is its parent's ID, a dot and its own ID, so a subagent whose ID starts with `w`
has the same prefix. The smallest case is a subagent `w1` of `agent` in a second
repository: its session `claude-code.agent.w1.wda25bcc6` is returned for
`agent`, so ending `agent` there would also end `w1`. Subagents whose IDs start
with another letter are not affected.

The seed is in `proptest-regressions/properties/hosts_hooks.txt`. The test is
unchanged. It passes since `sessions_of_host` compares `derived_from(id)` with
the host session's own ID (pull request #1943).

## What the command reader still refuses

A Python script on standard input whose own text holds both words is still
refused, even when it only edits a file. That happened during this work: the
installed LangSpan refused scripts that would have written these tests, though
none of them pushed. The tests of #1472 cover what its fix promises: a lone
Python or awk command that can only print, and a script followed by a Git
command. They do not say that every script holding the words is allowed.

## The table

| Bug | Fix | Property the bug violated | Status | Test, or why none |
| --- | --- | --- | --- | --- |
| #107 | 011d9d28 | "Outside any reported edit" appears only when neither a reported edit nor a noted shell command explains the version on disk. | Property test | `hook::properties::a_change_a_shell_command_explains_is_never_called_outside_any_edit`. Ignore the shell command's note. 24 cases. |
| #130 | ef973db7 | Two paths name one state directory exactly when they lead to one place, also before it exists. | Property test | `hosts_bugs::a_state_directory_is_the_same_one_by_every_path_to_it`. Compare the paths' text. 48 cases. |
| #170 | a7d58bbb | A registered root and a resolved one are one checkout exactly when they lead to one directory. | Property test | `hosts_bugs::a_checkout_is_the_same_one_through_every_link_to_it`. Compare the paths' text. 48 cases. |
| #194 | 2f8b4789 | A session is told of a name another worktree is adding when one of its files uses it or is its copy of the defining file, and not otherwise. | Property test | `daemon::index_queries::properties::a_session_is_told_of_a_name_its_files_define_or_use`. Leave out the defining file. 16 cases. |
| #288 | 54a2d0d2 | No option makes the background watcher exit with a failure. | Property test | `flags::properties::no_option_makes_the_background_watcher_fail`. Return the usage error. 128 cases. |
| #614 | 6bc5f4d8 | A session's first briefing names the sessions already in its repository's other worktrees, with no scan having run. | Property test | `daemon::index_queries::properties::a_first_briefing_names_peers_in_linked_worktrees_before_any_scan`. Don't read the repository at registration. 8 cases. The test makes the coordinator's two calls itself; it starts no coordinator. |
| #719 | 7d5dae09 | A Hermes session is placed in the directory its own row records, however many sessions share the gateway. | Property test | `hook::hermes::state::properties::a_hermes_session_is_placed_only_where_its_own_row_says`. Answer from any row. 32 cases. |
| #898 | 230554b3, 83adad3d | A whole-file write is admitted only when the file is absent or its version on disk is the last one the session was given. | Property test | `hosts_bugs::a_whole_file_write_needs_the_version_on_disk`. Don't refuse an unread file. 256 cases. This issue is #957, #958 and #959 together. |
| #941 | None | — | None | Closed as not planned: all eight calls worked when retested on the reported version, so there is no fix to undo. `flags::properties::the_state_directory_variable_acts_as_the_flag` still checks what the report asked for, that the variable acts as the flag. It passes 128 cases, and fails when the variable is not read. |
| #957 | 230554b3 | As #898; a refusal gives the session the version on disk, so its repeat is admitted. | Property test | `hosts_bugs::a_whole_file_write_needs_the_version_on_disk`. Don't refuse an unread file. 256 cases. |
| #958 | 83adad3d | A write that states a whole file is marked as one, and a replacement never is. | Property test | `hook::properties::every_whole_file_write_is_marked_as_one`, for Claude Code and Antigravity. Leave Antigravity's `write_to_file` unmarked. 256 cases. Cursor and Hermes mark theirs inside larger functions, so only example tests cover them. |
| #959 | e053bb05 | — | None | The work was a recorded run against the real Antigravity host. It changed no behavior. |
| #1005 | 13222c10 | A message is offered at each of its reader's briefings until one whose reply was written, and at none after it. | Property test | `hosts_bugs::a_message_is_owed_until_a_reply_that_carried_it_is_written`. Count a message as read when it is offered. 24 cases. |
| #1014 | a71e8e50 | — | None | The change was to a benchmark's test and its evidence. |
| #1015 | 13222c10 | A peer's in-flight signature is offered at each briefing until one whose reply was written, and at none after it. | Property test | `hosts_bugs::an_inflight_signature_is_owed_until_a_reply_that_carried_it_is_written`. Count a signature as seen when it is offered. 24 cases. |
| #1145 | 98c7b881 | — | None | Tests found the real host on the machine. The fix lets a test name a simulated one. |
| #1286 | 5ac4ae67 | — | None | A flaky test's timing: a workspace scan arrived late. |
| #1294 | c53d8c63 | A pre-tool call that a busy coordinator can't answer is asked again while time is left, never past the deadline, and never once it has a decision. | Property test | `hook_workspace::deadline::properties::a_busy_coordinator_is_asked_again_until_it_answers_or_time_is_up`. Don't retry. 256 cases. |
| #1296 | 0401d245 | — | None | The test's own admission expired before its reply. The product's part is #1294. |
| #1304 | None | — | None | Closed as not planned, with no fix to undo. |
| #1305 | None | — | None | Closed as not planned, with no fix to undo. It has the same symptom as #1294. |
| #1312 | None | — | None | Closed as not planned, with no fix to undo. |
| #1313 | None | — | None | Closed as not planned, with no fix to undo. |
| #1316 | b1e2c960, 53b63d91 | Text a command only prints or stores is not read as a push, and text a shell runs is. | Property test | `hook::properties::push::text_a_command_only_carries_runs_no_push`. Scan every argument, as before b1e2c960. `hook::properties::push::text_a_shell_runs_is_refused`. Don't treat `source`, `.` and `builtin` as running text, nor a pipe after `)` as input, as before 53b63d91. 256 cases each. |
| #1333 | dc242faf, 86f745d9 | Repairing or removing LangSpan's Codex block keeps every other line of the file, whatever tables another tool wrote inside the block. | Property test | `hosts_bugs::tables_another_tool_wrote_in_the_codex_block_survive_a_repair`. Take every line in the block as LangSpan's. 256 cases. |
| #1335 | 07955159 | A rename is held only for a caller that is uncommitted now, in a worktree that still exists. | Property test | `daemon::index_queries::properties::a_rename_is_held_only_for_callers_uncommitted_now`. Use the files that were uncommitted at the last scan. 8 cases. The part of the fix about renames that narrow visibility is not tested here. |
| #1336 | e5fa5a6f, d727abd7 | A file's name never makes a command that reads it a push, and a program so named is refused where it may run. | Property test | `hook::properties::push::reading_a_file_named_for_a_push_runs_none`. Treat every `sed` as able to run a command. `hook::properties::push::a_program_named_for_a_push_is_refused_where_it_may_run`. Let an underscore join a word, as e5fa5a6f did and d727abd7 took back. 256 cases each. |
| #1377 | 4ec232d8, a5421f75 | — | None | A debug build under load missed the test's time budget. The fix changed the tests only. |
| #1402 | 249803d9 | A directory is said to be outside any repository only when Git said so; a timeout is reported as one. | Property test | `hook::properties::only_git_says_a_directory_is_in_no_repository`. Give the timeout the other message. 24 cases. |
| #1408 | 35d05fbf | A shell call that starts by entering a checkout is observed in that checkout. | Property test | `hook::properties::a_shell_call_is_observed_in_the_checkout_it_enters`. Use the session's own checkout. 24 cases. It checks which checkout is chosen, not the whole hook call. |
| #1451 | 43ca2f2f | A finished subagent's sessions end in every repository it worked in, and no other session does. | Property test | `hook::properties::ended::a_finished_subagent_ends_in_every_repository_and_no_other_session_does`, which runs the stop hook against a coordinator thread over a real store. End only the session where the subagent stops. 8 cases. `hook::properties::a_host_sessions_ids_are_found_in_every_repository` and the red test above check the older lookup it uses. The fix's other part is the wording of a held commit, and the command-reader part of the issue is #1472. |
| #1472 | 60c30d00, 4ab3c4a4 | A push that is only mentioned in printed text is not one, and one in command position is. | Property test | `hook::properties::push::a_program_that_only_prints_runs_no_push`. Don't recognize a command that only prints. `hook::properties::push::a_script_is_not_judged_by_the_git_command_after_it`. Judge the script by the whole command line. 256 cases each. |
