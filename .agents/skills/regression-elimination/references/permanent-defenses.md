# Permanent defenses: a worked example

[EXE-012](../../../../docs/engineering-standard.md#every-failure-leaves-a-permanent-defense)
asks that each failure leave a defense against its class, in the lowest of
Lauren Tan's four layers of trust that can hold it:

1. the codebase: an API, a type or a structure that makes the mistake
   impossible;
2. static checks: a lint, a ratchet, a type check or a test;
3. verification: runtime or formal;
4. explanatory text, only for what needs human judgment. A code comment is
   never the defense ([ADR 0064](../../../../docs/adr/0064-block-code-comments-in-favor-of-checks.md)).

These are seven failures from the work on epic
[#1142](https://github.com/Langspan/LangSpan.dev/issues/1142) on
4 December 2026. For each, the table gives the weak response, the permanent
one and whether the permanent one exists.

| Failure | Weak response | Permanent response | Status |
| --- | --- | --- | --- |
| Hook test harnesses timed out under the landing gate's load. The hook's default budget of 1.5 s was too short with six shards running, so it answered "hook deadline elapsed before coordination" and the gate blamed the candidate. | Rerun the gate, or call the tests flaky. | Construction for the shared harness: `support::hook_call` and the per-suite harnesses pass `--budget-ms 4000`, the largest the hook accepts (`348cbefb`, `ebaf16d2`). Production budgets are unchanged. | Done for the suites that exist. A new suite that starts the hook itself can still omit the budget; no check covers that. |
| `promote --merge` refused every run with "a previous promotion could not be placed in trunk's history". Promotion pull requests that had `main` merged in before a squash merge left no placed head or tree. | Promote by hand, or skip the check. | A test: `a_squashed_promotion_with_main_merged_in_is_placed_by_its_merge_commit` failed before the fix in `0a59075d` and passes after it. A mutation of the new ancestor check fails the unsynced case. | Done. |
| The landing gate's leftover-process check flagged other agents' shells. `leftovers` in `scripts/check.sh` matches any process whose arguments contain the target directory's path, so another session's command in the same checkout counts as a leak. | Stop the other process, or rerun. | An enforced check that identifies only the processes the check's own run started, such as by process group or an inherited marker, with a test that a foreign process naming the path is ignored. | Not built. Issue drafted. |
| The documentation test `tests/tool_count_in_docs.rs` read a percentage followed by the words "tool errors" as a stated count of tools. | Reword the sentence (`64f7718c`). The test is unchanged. | A test: the count finder stops treating a number as a count when punctuation separates it from the word "tool", with that case added to its own unit test. | Not built. Issue drafted. |
| `commit --mine --adopt SESSION` was refused with `session_ended` while adopting an ended session's work. The core raises that code when the adopting session itself is finished (`sessions/adoptable.rs`). | Commit the files by explicit path. | A test that reproduces the refusal from the same session history, then a fix that resolves the adopter to the live session, or a refusal that names the session it found ended. | Not reproduced or built. Issue drafted. |
| A reviewer's fix stayed uncommitted because two agents had edited the same file. | The lead relays the change by hand. | A test with two live sessions holding uncommitted lines in one file, in which each session's `commit --mine` commits its own lines or names the other session and the command that resolves the hold. | Separate edits and a refused overlap are covered by `each_writer_can_commit_its_own_lines_of_a_named_shared_file` and `a_refused_review_fix_reaches_the_other_writer_at_its_next_prompt` in [the commit guard tests](../../../../tests/commit_guard.rs). |
| The gate runs the candidate's own gate script, so a candidate can change the check it lands under. | Review the gate script by hand in each change. | Construction: the gate's files come from the base revision. The owner decided this in issue [#1153](https://github.com/Langspan/LangSpan.dev/issues/1153), part S2. | Decided, not built. Drafted as a comment on #1153 rather than a new issue. |

Only the first row uses construction, and only within the shared harness.
The pattern to avoid is the fourth row's: a reworded document that satisfies
the check while the check keeps the same false positive.
