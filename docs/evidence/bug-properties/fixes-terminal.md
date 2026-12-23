# Fixed terminal bugs and the properties they violated

Bugs in the swarm, tmux, terminal, process and dispatch code, read at
`28a929e3`. The columns and statuses are those of
[the main table](README.md#what-the-status-column-means). Nine bugs have a
property test (one, for #956, since removed), two need a process and ten have
no property.

Run the tests, with the other property modules, by
`cargo nextest run -p langspan --lib --test properties -E 'test(/properties::/) | binary(properties)'`:
65 run, 0 failed.

## How each test was shown to fail

On 22 December 2026 the logic of each fix was undone by hand in one place (the
mutation named), the tests ran 10 times with fresh seeds, and the source was
restored. Each test failed in all 10 runs, for the reason its property states.
"Seed" is the start of the first failing case's proptest seed.

## The table

| Bug | Fix | Property the bug violated | Status | Test, or why none |
| --- | --- | --- | --- | --- |
| #239 | a65ba50c | A coordinator serves exactly while the private directory it started with is at its path. | Property test | `daemon::unix::properties::a_coordinator_serves_exactly_the_private_directory_it_started_with`, 64 cases. Fails without the fix (mutations: a replaced directory not noticed, seed `4136b388`; a removed one not noticed, seed `fc302cc8`). That the process then exits is `tests/coordinator_lifetime.rs`. |
| #329 | f427bfd2 | A panic on any coordinator thread ends the process. | Needs a process | The panic hook ends the process it runs in, so each case needs its own coordinator. `coordinator_lifetime::a_coordinator_thread_that_panics_stops_the_coordinator` and one test for each worker thread. |
| #943 | — | — | None | Closed as a duplicate of #883, itself closed as not planned. No fix landed; [the problem remains](#not-fixed). |
| #956 | 0afc2b44 | A parked issue never starts, from the pass that reads the parked file on. | Property test | `dispatch::properties::a_parked_issue_never_starts_from_the_pass_that_reads_it_on`, 256 cases. Fails without the fix (mutation: parked issues not skipped, seed `c714b48d`). Both went on 23 December 2026, with `langspan dispatch`; no test covers this now, and nothing parks an issue. |
| #1288 | 2ef0a2f1 | — | None | A test's own timing: the stub could be cut off before it wrote. |
| #1295 | de5df88d, 809dc780 | — | None | A test's own timing: it read the stub's file before it was complete. |
| #1311 | f8bcafc6 | A between-steps watcher ends at its first poll after its turn's stop or the next prompt, and a session has one watcher at most. | Property test | `hook::between_steps::watch_turn::properties::a_watcher_lives_exactly_as_long_as_its_turn`, 32 cases. Fails without the fix (mutations: a changed turn mark ignored, seed `e33a1a64`; a watcher started after its turn's stop, seed `8e21d341`). |
| #1315 | b4cfba4d, b439e61a | A return finds the swarm's window exactly when an open pane carries the swarm's own tag. | Property test | `tmux::handoff::properties::a_return_finds_the_window_exactly_when_an_open_pane_has_the_swarms_own_tag`, 32 cases, with a script for `tmux`. Fails without either fix (mutations: only the first listed match confirmed, seed `7e769308`; a closed pane ends the search, seed `70a631e4`). |
| #1326 | 6e96699a | — | None | A test's own timing: it read the window name before the rename. |
| #1339 | 4c62f130 | No user-level hook group hides the project's hooks from Antigravity. | Property test | `terminal::a_user_level_group_never_hides_the_projects_hooks`, 256 cases. Fails without the fix (mutation: project hooks written to the user-level group's name, seed `7375f830`). |
| #1344 | 6a535de7 | — | None | A test's own timing: a fixed 5 s wait. |
| #1347 | 590e106f | An Antigravity member joins at the first hook of its pane that delivers a brief, and at no other. | Property test | `terminal::an_agy_member_joins_at_the_first_hook_that_delivers_a_brief`, 256 cases. Fails without the fix (mutation: only `SessionStart` joins, seed `13d8705d`). It checks the coordinator's half; that the hook sends `PreInvocation` is `tests/antigravity.rs`. |
| #1348 | b418d70a | A user-level entry leaves the state directory out exactly when it is the default under `HOME`. | Property test | `install::properties::an_entry_follows_the_variable_exactly_when_it_was_set_up_for_the_default`, 256 cases. Fails without the fix (mutation: every directory named, seed `7165c1f3`). |
| #1351 | 6bbbef52 | — | None | A test assumed one of two supported orders. |
| #1359 | — | — | None | Closed as not planned: one failure of a test's fake host, not reproduced. |
| #1399 | fbd59535, 1c8fb77d | — | None | Tests' own timing. The one shipped line lets a debug build's test budget reach a Git call; release builds keep 3 s. |
| #1400 | cc80e505, 29c74763 | — | None | A test's own race with the control pane. The product side is #1403. |
| #1403 | 0e8d3e39, 762fee2f | A stop outwaits a pane operation that ends within its wait, and a refusal names the holder. | Property test | `swarm::stop::properties::a_stop_outwaits_the_pane_operation_it_races_with` and `a_refused_caller_learns_who_holds_the_panes`, 16 cases each. Each fails without its part of the fix (mutations: no wait, seed `db94235e`; the holder not recorded, seed `391cca6e`). |
| #1404 | de6cc999 | — | None | A Windows build failure; the Windows build checks it. |
| #1780 | 91a6c551 | Hook trust doesn't depend on which path to one `HOME` is used. | Needs a process | The check asks a `codex` process, and the retry reads `HOME` from LangSpan's own environment. `swarm_launch::codex_sandbox::codex_member_uses_hooks_trusted_under_the_canonical_home`. |
| #1781 | 6d877d46 | A worker is told to run the launcher's own `langspan`, whatever its `PATH` finds. | Property test | `swarm::hosts::properties::a_worker_runs_the_launchers_langspan_whatever_its_path_finds`, 16 cases. Fails without the fix (mutation: the prompt names a bare `langspan`, seed `ec51f25f`). It sets the variable itself; that a pane gets it is `tests/swarm_launch/workspace.rs`. |

## Not fixed

Two dispatch problems, closed as duplicates of #883, were reproduced at
`28a929e3` with throwaway tests and disposable state directories.

- **#943, in part.** Closed admissions alone no longer grow a pass's read: 10
  and 1,500 of them both took 3 KB and no page. With 295 workspaces the status
  view leaves some out, and the pass then pages the whole state: 66 KB in 2
  pages with 10 closed admissions, 463 KB in 10 pages with 1,500.
- **#944.** A headless session prompted with "Resolve issue #7 in o/r." and
  then with a task notification has the summary `<task-notification>`. The
  next dispatch pass counted it as working but started a second agent on #7.
- **Found on the way.** With 200 recent headless sessions that hold no
  admission, the same read returned 88: the view drops sessions to fit, and
  dispatch doesn't look at how many it dropped.
