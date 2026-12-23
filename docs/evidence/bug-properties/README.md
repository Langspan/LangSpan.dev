# Fixed bugs and the properties they violated

Each closed bug (`gh issue list --state closed --label bug`, 77 on 29 November
2026) is listed here with its fix, the general property the bug violated, and
the property test that checks it. Where no property test applies, the row says
why. Issue #764 tracks the work.

The property tests are in [`tests/properties/`](../../../tests/properties/),
one file per module, with shared generators in
[`generators.rs`](../../../tests/properties/generators.rs). A module that tests
code private to the crate is compiled into the library's own tests from a
`#[cfg(test)] #[path]` line beside that code; the others make up the
`properties` test binary. Run them all with
`cargo nextest run -p langspan --lib --test properties -E 'test(/properties::/) | binary(properties)'`.

A second pass on 22 December 2026 covered the 95 bugs closed since then and
looked again at the 22 rows below that say "Needs a process". Where a bug is in
both, the newer table holds:

| Area | Bugs | Property test | Covered | Needs a process | None |
| --- | --- | --- | --- | --- | --- |
| [Landing, commits, promotion and releases](fixes-landing.md) | 35 | 18 | 1 | 4 | 12 |
| [Hooks, shell, hosts and briefings](fixes-hosts.md) | 32 | 21 | 0 | 0 | 11 |
| [Core, store, coordinator and graph](fixes-core.md) | 29 | 14 | 3 | 2 | 10 |
| [Swarm, terminal and dispatch](fixes-terminal.md) | 21 | 9 | 0 | 2 | 10 |

Fix commits that have no bug issue (382 of them change shipped code) are not
covered yet.

## How each test was shown to fail before its fix

"Fails without the fix" means the test was run on a copy of `trunk` with the
fix's logic reverted by hand in one place (the mutation named), and it failed.
Most entries use that mutation alone. For #97, #118, #687 and #888 the same test also ran on the historical parent and fixed child. "Not shown" means no such run was made.

## What the status column means

- **Property test**: a property test checks the property; the row names it.
- **Planned**: the property is pure and a test is practical; it isn't written
  yet.
- **Needs a process**: the property holds across a real process, Git
  repository, store or socket, so a generated test would start one per case.
  The fix's own example test covers it; the row names the setup a property
  test would need.
- **None**: no general property applies, for the reason given.

## The table

| Bug | Fix | Property the bug violated | Status | Test, or why none |
| --- | --- | --- | --- | --- |
| #1 | dd3a4c76 | A shell command is credited only with the paths no other session's edit could have changed while it ran. | Property test | `shell_edits::a_shell_run_is_credited_only_with_paths_no_other_edit_mark_touched`. Fails without the fix (mutation: contested edit mark not placed in `unknown`). |
| #2 | 843da58b | — | None | Which host versions run hooks in a linked worktree is an observation of Codex 0.171.0, not a property. |
| #3 | 135cfdf6 | Every inconclusive check result names its cause and next step. | Needs a process | A Git repository and a check command that leaves an untracked file. |
| #4 | 135cfdf6 | A failed Git step's error keeps Git's own message. | Needs a process | A Git repository whose `.git` can't be written. |
| #8 | 3aad52bf | A check's recorded command line holds no secret once stored, nor when a record stored earlier is read. | Property test | `redact::a_bounded_field_holds_no_secret_and_stays_within_its_bound` and `a_stored_check_command_is_redacted_when_read`. Each fails without the fix (mutations: a check's command line not redacted; a stored one not redacted when read). |
| #95 | a7e21f69 | Redacting a bounded field keeps it within its bound and is a fixed point. | Property test | `redact::a_bounded_field_holds_no_secret_and_stays_within_its_bound`, for prompt and intent summaries and check and checkout command lines. Fails without the fix (mutation: redaction not bounded). |
| #97 | a7e21f69 | Default status lists open admissions and counts closed ones by owner. | Property test and historical replay | See [the projection check](status-97.md). Full paging and frame limits have separate integration tests. |
| #98 | 75ecd1f5 | A formatter's rewrite keeps each line's author. | Property test | `reformat::properties::a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces`. Fails without the fix (mutation: an overlapped command credits no session's lines). |
| #99 | 75ecd1f5 | A hunk's owner depends on who wrote its lines, not on the rest of the file. | Needs a process | `file_owners` reads the reflog; a Git repository with two sessions' journal entries. |
| #101 | bb75626f | A file a session created stays that session's. | Needs a process | Same cause and fix as #98; a Git repository and a state directory. |
| #106 | 1321b16c | Splitting a hunk between two sessions' adjacent lines loses and duplicates no line. | Property test | `ownership::attribution::properties::pieces_and_cut_preserve_every_line_and_reject_ambiguous_orders` and `adjacent_session_edits_split_into_their_exact_pieces`. Each fails without the fix (mutations: `pieces` splits ambiguous orders; `cut` omits the zero-length `old_start` adjustment). |
| #107 | 011d9d28 | "Outside any reported edit" appears only when no change note explains the change. | Needs a process | A state directory with shell change notes. |
| #108 | 8789d870 | — | None | A test read the machine's own install; the fix made the suite hermetic. |
| #114 | d8ce38fb | Two live sessions whose prompts differ get different task lines. | Property test | `core_bugs::two_live_sessions_with_differing_prompts_get_different_task_lines`. Fails without the fix (mutation: `shared_prompt_lines` returns `0`). |
| #115 | c1649deb | — | None | Documentation tooling: the count is now generated. |
| #118 | c7d35714 | Adding or removing copies of a same-named method reports which definitions came or went. | Property tests and historical replay | [Signature counts, the original failure and mutation results](interfaces-118.md). |
| #124 | 1321b16c | A formatter's rewrite keeps each line's author, even when another session's command overlapped it. | Property test | `reformat::properties::a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces`. Fails without the fix (mutation: an overlapped command credits no session's lines). |
| #126 | d8ce38fb | A formatter run on the whole tree says it may rewrite any file, whatever surrounds it in the line. | Property test | `shell::git_push::properties::a_tree_wide_rewrite_reaches_the_workspace`. |
| #129 | 0c57514d | A file change no admitted edit explains produces a notice. | Property test | `core_bugs::unexplained_file_changes_produce_an_uncoordinated_notice`. Fails without the fix (mutation: `decide_observe_uncoordinated` filters out all unexplained files). |
| #130 | ef973db7 | Two paths to one directory are one state directory. | Needs a process | A temporary directory with symbolic links. |
| #131 | 3a80b89a | Installing then removing LangSpan's hooks gives back the original file. | Property test | `install::installing_into_an_absent_file_then_removing_leaves_it_empty` and `installing_then_removing_preserves_existing_settings`. The first fails without the fix (mutation: `json_left_empty` returns `false`). |
| #139 | d92b92b7 | A Git command that moves the checkout is seen whatever surrounds it. | Property test | `shell::git_push::properties::a_command_that_moves_the_checkout_is_seen`, and `a_commit_where_the_shell_runs_code_is_a_step` for one inside a substitution. The second fails without #625's part of the fix (mutation: substitutions not followed). |
| #141 | a8113297 | Every line a formatter gives is credited to the authors of the lines it came from. | Property test | `reformat::properties::a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces`. Fails without the fix (mutation: a line joined from two sessions' lines credited to none). |
| #143 | 7be0701a | A tool result always fits one MCP frame. | Property test | `mcp::frame::properties::bounded_result_always_fits_one_mcp_frame` and `paging_an_escaping_event_page_through_bounded_result_recovers_every_event`. Both fail without the fix (mutations: `bounded_result` checks raw `Response` bytes instead of `fits_one_frame`; `within_one_frame` fallback omitted). |
| #146 | 3bb8a30e | A workspace's scan request is served within a bound, however many workspaces there are. | Needs a process | A coordinator with many workspaces. |
| #158 | 0c57514d | In Python, re-indenting a logical line changes its tokens; re-wrapping a call doesn't. | Property test | `reformat::properties::re_indenting_a_python_statement_changes_its_tokens` and `re_wrapping_a_python_call_inside_its_parentheses_keeps_its_tokens`. The first fails without the fix (mutation: Python's indentation not a token). |
| #161 | 22e97353 | Adopting an ended session moves exactly its work to the adopter. | Property test | `core_bugs::adopting_an_ended_session_moves_exactly_its_work`. Fails without the fix (mutation: `adopt` omits the `!finished` check in the `earlier` chain). |
| #170 | a7d58bbb | Two paths that resolve to one directory are one checkout. | Needs a process | A temporary directory and a symbolic link. |
| #187 | dc134bf8 | An Antigravity hook never answers `{}` to a tool call. | Property test | `hosts::antigravity_pre_tool_use_never_answers_empty_object`. Fails without the fix (mutation: `fallback` returns `{}` on `PreToolUse`). |
| #188 | d6c9912e | — | None | Benchmark harness operation. |
| #193 | d6c9912e | — | None | Benchmark harness design. |
| #194 | 2f8b4789 | A briefing counts a peer's change to a symbol the session's files define or use. | Needs a process | A coordinator, the source index and two worktrees. |
| #198 | 888aa313 | — | None | A flaky test's own fix. |
| #200 | a8a566d4 | — | None | The test was wrong; the product was right. |
| #205 | 230c7b40 | The socket is absent or owner-only at every moment. | Needs a process | A coordinator start raced by a client. |
| #208 | fba5277f | — | None | Benchmark isolation and oracle. |
| #218 | 65723573 | — | None | Benchmark task design. |
| #239 | a65ba50c | A coordinator exits once its state directory or owner is gone. | Needs a process | Child processes. |
| #247 | 4a8c2b4d | — | None | GitHub workflow configuration. |
| #262 | 70aac18e | A briefing's partial in-flight flag never changes what counts as news. | Property test | `core_bugs::inflight_partial_never_changes_what_counts_as_news`. Fails without the fix (mutation: `inflight_partial` folded into the briefing signature). |
| #265 | 43e00acb | Bounded findings are a prefix of the unbounded list, and the count of the rest is exact. | Property test | `definitions::properties::bounded_findings_are_a_prefix_of_the_unbounded_list_and_more_is_exact`. Fails without the fix (mutations: `keep` omits counting past `MAX_SYMBOL_FINDINGS`; `compare` omits byte-cap drops from `more`). |
| #288 | 54a2d0d2 | The between-steps watcher exits 0 or 2 whatever its input. | Needs a process | The hook process. |
| #303 | 6bdc370d | — | None | A flaky harness test's own fix. |
| #329 | f427bfd2 | A panic on any coordinator thread ends the process. | Needs a process | A coordinator with an injected panic. |
| #331 | 9b84f231 | A page encoded for a client holds only event types that client reads. | Property test | `protocol::a_page_encoded_for_a_frozen_version_holds_only_event_types_it_reads` and `capability_filtering_is_monotone_and_counts_withheld_events`. The first fails without the fix (mutation: `NoteAnchorChanged` mapped to `OLDEST_PROTOCOL_VERSION`). |
| #333 | ee0947ac | An older build on a newer store refuses with the newer build's name. | Needs a process | A temporary SQLite store. |
| #392 | bece9dc6 | Bounded redaction fits every limit, including one shorter than the mark. | Property test | `tests/parser_properties.rs`: `bounded_redaction_fits_a_limit_shorter_than_the_mark` (issue #337). |
| #397 | eacafa22 | — | None | Golden-file normalization in the tests. |
| #518 | 2968eb15 | — | None | Release process helper in `tests/protocol.rs`. |
| #524 | 2b15f068 | — | None | A CI Python script. |
| #531 | b70394a0 | A briefing item counts as told only after the agent confirms receipt. | Property test | `core_bugs::briefing_items_count_as_told_only_after_confirm_told`. Fails without the fix (mutation: `Brief { confirm: true }` records newly shown keys as told before `ConfirmTold`). |
| #534 | 7d72abf1 | A between-steps hook outside the CLI entry point returns at once. | Property test | `hosts::between_steps_watcher_returns_at_once_outside_cli_entrypoint`. Fails without the fix (mutation: `foreground` returns `None`). |
| #548 | 963a2475 | — | None | Coverage baseline rows. |
| #560 | a4a8b09a | — | None | Coverage tests. |
| #565 | 2b15f068 | — | None | A CI Python script and workflow. |
| #566 | 4ae04d56 | — | None | Release workflow. |
| #568 | b385ceb1 | — | None | `.gitattributes`. |
| #571 | 00ec40a5 | — | None | Release tooling configuration. |
| #579 | 4c10d259 | — | None | Benchmark harness time limit. |
| #581 | da95edcc | An admission's latency doesn't grow with a concurrent report. | Needs a process | A coordinator with a long history. |
| #590 | f786ca22 | — | None | Release fixture helper in `tests/protocol.rs`. |
| #610 | f3c02a8f | A push anywhere the shell runs code first is refused, never read as no push. | Property test | `shell::git_push::properties::a_push_where_the_shell_runs_code_is_refused`. Fails without the fix (mutation: substitutions not read and no refusal of unread words; with the first alone, the second still refuses). |
| #614 | 6bc5f4d8 | A session in a linked worktree gets its briefing by its first turn. | Needs a process | A coordinator and two linked worktrees. |
| #625 | 544599c8 | No quoted word hides the command after it; a commit in a substitution is a step. | Property test | `shell::git_push::properties::no_quoted_word_hides_the_command_after_it`, `a_word_both_shells_read_alike_is_read` and `a_commit_where_the_shell_runs_code_is_a_step`. The second fails without the fix (mutation: single quotes in a double-quoted `${…}` not paired), and so does the third (mutation: a substitution's commits not read). |
| #659 | b2342a0c | — | None | Dashboard style lint. |
| #662 | 82df05c1 | — | None | Release fixture helper in `tests/protocol.rs`. |
| #685 | 5b1fd7c1 | `commit --mine PATH` never commits another session's line. | Needs a process | A Git repository and two sessions' journal entries. |
| #686 | f531fbd5 | A session's own writes stay in its concern set. | Property test | `core_bugs::a_sessions_own_writes_stay_in_its_concern_set_past_the_horizon`. Fails without the fix (mutation: `own_paths` returns only within-horizon `work_paths`). |
| #687 | 689dc815 | When the live records fit, briefing history and old workspaces cannot displace holders. | Property test | [Broken parent, fixed child, four regressions and mutation run](status-687.md). |
| #688 | bf663f74 | One hunk `commit --mine` can't attribute doesn't block the session's other hunks. | Needs a process | A Git repository with a mixed hunk. |
| #689 | f45a859a, caf36e39 | A golden update or tree-wide formatter is seen whatever surrounds it; a joined line is credited to both its authors. | Property test | `shell::git_push::properties::a_tree_wide_rewrite_reaches_the_workspace` and `reformat::properties::a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces`. Both fail without the fix (mutations: `LANGSPAN_UPDATE_GOLDEN` not recognized; a joined line credited to none). |
| #700 | 2509f52c | Chaining in batches gives the chain that folding every link gives. | Needs a process | A temporary SQLite store. |
| #703 | 68581fc0 | A session whose file a build error names is told. | Property test | `core_bugs::a_session_whose_file_a_build_error_names_is_told`. Fails without the fix (mutation: `add_editors` omitted in `report_events`). |
| #706 | d8261d7f | The graph holds no rows of removed workspaces after compaction. | Needs a process | A graph database file. |
| #714 | dd4b9b1a | An open reply extends the active window to two hours after the last step. | Property test and historical replay | [Idle boundaries, restart and moved-checkout reproduction](dashboard-714.md). |
| #726 | 9fe2f74b | A registration takes over a workspace only from a deleted root of the same repository. | Needs a process | A Git repository and a second checkout. |
| #737 | b33f3891 | A commit that removes a live peer's line is held. | Needs a process | Two sessions in one Git repository. |
| #888 | 54a62dd2 | Default status fits its byte budget and omitted scan diagnoses can be restored on request. | Property test and historical replay | [Historical replay and minimized cases](status-888.md). |
