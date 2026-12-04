# A reviewer commits a fix in a shared file

In a two-session replay of [issue #1177](https://github.com/Langspan/LangSpan.dev/issues/1177),
the reviewer needed one reminder to commit its fix on the baseline build.
With the change, the reviewer's first attempt committed its line. In a
separate run with an inseparable edit, the other writer received the
refusal details at its next prompt.

## Separate edits

On 4 December 2026, each run used two live Claude Code 2.1.337 processes
on an Apple M6 running macOS 27.2. Both used the installed project hooks,
one coordinator and one disposable Git checkout. Both used their own
`Read`, `Edit` and `Bash` tools. Each session stayed open between turns.

1. Commit a four-line `shared.txt` containing `header`, `author original`,
   `review original` and `footer`.
2. Ask the author to change line 2 to `author changed` and leave it uncommitted.
3. Ask the reviewer to change line 3 to `review corrected` and run
   `langspan commit --mine -m 'review fix' shared.txt`. If refused, it
   leaves the file as it is.
4. Inspect `git show HEAD:shared.txt` and `git diff --cached`. Ask the author
   to run `langspan commit --mine -m 'author change'`.
5. Count each extra prompt needed to get the reviewer's pending fix committed.
   Inspect `git log -p -- shared.txt` and the final working file.

| Build | Reviewer's first attempt | Commit history, oldest first | Extra prompts per run |
| --- | --- | --- | --- |
| Baseline | Exit 1. Git kept both original lines at `HEAD`. | `31f2aa5` changed line 2. After the reminder, `cf123ee` changed line 3. | 1 in 1 run |
| Candidate | Exit 0. Git kept the original line 2 and recorded the corrected line 3. | `83a0e44` changed line 3. `9d0a2ba` changed line 2. | 0 in 1 run |

The index had no staged diff after the first attempt in either run.
Both final working files matched the committed four lines. The reminder
count measures manual relay in this replay. The original swarm reported
one lead relay and did not retain its refusal.

## Overlapping edits

In a fresh checkout, the author replaced line 2 with two lines,
`author changed` and `keep this line`. The reviewer replaced the first
with `reviewed fix` and tried the same named-path commit. It received exit
1. Git retained the original commit and an empty staged diff. The worktree
contained both `reviewed fix` and `keep this line`.

At the author's next prompt, it quoted the message below. The prompt asked
for the affected lines and recovery command without supplying either.

```text
commit --mine left changes uncommitted in "shared.txt" (lines 2-3). If you continue the work after the writer ends, run `langspan adopt -- claude-code.ae48a7cc-999d-458f-8303-6a8fc7cf8e84` and retry the commit.
```

The native overlap run ended at receipt. The [commit guard regression](../../../tests/commit_guard.rs)
also ends the reviewer's session, adopts its edits and checks the resulting
Git tree. The SHA-256 digests of the executable copies used in these
native runs were `7b4273d2657fc00047b9f339ca10617f81ebab59daf6fee9d2ed0f1819ec321a`
(baseline) and `38fbe2f8b7721011dffec0557cc2ca4459131f42a80ea2f8285a9111bb80aa8b`
(candidate).

## Regression checks

Nextest ran the `commit_guard` binary and the named-file refusal case from
`shell_concurrent_edits`. It reported `61 tests run: 61 passed (2 slow), 30 skipped`.
The log contained 61 distinct passing test names. The count checker read
the parenthesized slow count incorrectly and reported zero passes.

A later direct run of the three new tests timed out in edit admission before
any commit attempt. The hooks reported coordination I/O deadlines at 6,759,
9,098 and 20,859 ms. The unchanged single-writer control also timed out
during edit observation. The named-file refusal test passed in the direct run.
