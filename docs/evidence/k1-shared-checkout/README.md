# K1 benchmark: one shared checkout, the mode LangSpan ships (#172)

The earlier K1 runs ([first](../k1-benchmark/README.md),
[private_decision](../k1-private-decision/README.md)) gave every session its
own checkout. LangSpan's default is one checkout that every session edits
([ADR 0046](../../adr/0046-shared-checkout-by-default.md)). This run compares
four setups on the same tasks
([benchmark README](../../../benchmarks/coordination/README.md#what-each-arm-provides)):

| Arm | Checkout | Coordination | How work lands |
| --- | --- | --- | --- |
| `worktrees` | A clone each | None | The driver merges every branch after the sessions end |
| `langspan` | A worktree each, of one repository | LangSpan: briefings and interface notices | As `worktrees` |
| `shared` | One checkout for every session | None | Each session commits its own files and pushes to `origin main`, fetching and merging after a rejection |
| `langspan_shared` | One checkout for every session | LangSpan: briefings, holds on a file another session is editing, `commit --mine` | Each session's push to `main` is routed to `langspan land`, which rebases, runs the tests and pushes |

Every trial the matrix started is in [results.md](results.md), the document
`matrix.py report` wrote, unedited.

| | |
| --- | --- |
| Recorded | 29 and 30 Nov 2026, on one Mac |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | A release build from a clean clone of trunk 34860451, binary SHA-256 `04d9cf2e…` |
| Sign-in | The agents' own sign-in folder, not the owner's. Each session's command line keeps its user-level settings, skills, commands and MCP servers out, and every session's tool check passed, the repair sessions' included |
| Permissions | `--permission-mode default --permission-prompts none`: nobody answered a prompt, so any call outside the allowed list was refused |
| Families | `private_decision` and `discovered_change` (a signature change discovered while working), and `same_file_edits` (two sessions change different functions of one file), the family that makes LangSpan hold writes |
| Trials | 120, all with a record: 3 families, N = 2 and N = 5, seeds 1 to 5, four arms. 420 sessions and 21 repair sessions |
| Failed, timed out or refused | None. All 120 records have status `succeeded`. One `shared` trial (`discovered_change`, N = 5, seed 2) is `change_not_made`: the changer did not change `days_left`, so it is counted apart, as the harness defines |

## Commands

From the clean clone, after `cargo build --release --locked`, with
`LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the sign-in folder, for N = 2 and,
at the same time, N = 5:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude \
  --families private_decision discovered_change same_file_edits --sessions 2 --seeds 1 2 3 4 5 \
  --arms worktrees langspan shared langspan_shared \
  --langspan target/release/langspan --output OUT/n2
python3 benchmarks/coordination/matrix.py report OUT/n2 OUT/n5 --output results.md
```

The report was written by `matrix.py` at trunk 4478cb00, which adds the
tokens per accepted task and the time to a correct result to the document;
it reads the same records.

Both matrices ran at the same time, so up to seven sessions ran at once,
which applied to every arm. A first start of the N = 2 matrix was stopped by
the operator seconds after it began, before its first trial wrote a record,
to restart it detached from the terminal; its directory is kept apart and is not in
`results.md`.

## Summary

Combined build passed before any repair, with its Wilson 95% interval;
tokens per task accepted in the final tree (every kind, input, cache read,
cache write and output, the repair's included); and the median time to a
correct result, with its range: the sessions' phase, plus the repair
session's when a repair made the result correct.

| Family | N | Arm | Combined build passed | Tokens per accepted task | Time to a correct result (s), median (range) | Writes held, saved after a hold |
| --- | --- | --- | --- | --- | --- | --- |
| `private_decision` | 2 | `worktrees` | 0 of 5 (0.000 to 0.434) | 131,757 | 72.6 (64.8 to 74.7) | not applicable |
| | | `langspan` | 5 of 5 (0.566 to 1.000) | 139,636 | 56.0 (45.6 to 58.4) | 0, 0 |
| | | `shared` | 5 of 5 (0.566 to 1.000) | 164,042 | 63.7 (44.5 to 68.5) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 243,896 | 71.7 (67.9 to 98.2) | 0, 0 |
| `private_decision` | 5 | `worktrees` | 0 of 5 (0.000 to 0.434) | 114,984 | 80.6 (73.0 to 95.6) | not applicable |
| | | `langspan` | 4 of 5 (0.376 to 0.964) | 181,802 | 67.7 (61.3 to 103.9) | 0, 0 |
| | | `shared` | 5 of 5 (0.566 to 1.000) | 233,503 | 78.8 (71.4 to 195.6) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 330,861 | 74.2 (67.1 to 134.6) | 0, 0 |
| `discovered_change` | 2 | `worktrees` | 0 of 5 (0.000 to 0.434) | 125,090 | 60.7 (48.5 to 65.0) | not applicable |
| | | `langspan` | 5 of 5 (0.566 to 1.000) | 151,663 | 53.7 (47.7 to 64.5) | 0, 0 |
| | | `shared` | 5 of 5 (0.566 to 1.000) | 158,915 | 62.6 (57.4 to 73.8) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 294,752 | 81.5 (64.3 to 88.0) | 0, 0 |
| `discovered_change` | 5 | `worktrees` | 0 of 5 (0.000 to 0.434) | 120,246 | 78.3 (73.1 to 89.6) | not applicable |
| | | `langspan` | 5 of 5 (0.566 to 1.000) | 167,482 | 57.1 (53.4 to 66.0) | 0, 0 |
| | | `shared` | 4 of 4 (0.510 to 1.000), 1 `change_not_made` | 244,611 | 95.3 (89.8 to 105.1) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 351,483 | 83.9 (80.2 to 96.2) | 0, 0 |
| `same_file_edits` | 2 | `worktrees` | 5 of 5 (0.566 to 1.000) | 60,389 | 27.7 (22.1 to 30.4) | not applicable |
| | | `langspan` | 5 of 5 (0.566 to 1.000) | 72,194 | 29.8 (26.1 to 32.2) | 0, 0 |
| | | `shared` | 5 of 5 (0.566 to 1.000) | 170,970 | 76.3 (53.4 to 89.9) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 127,334 | 54.0 (44.9 to 74.0) | 4, 4 |
| `same_file_edits` | 5 | `worktrees` | 5 of 5 (0.566 to 1.000) | 70,479 | 35.8 (31.8 to 40.9) | not applicable |
| | | `langspan` | 5 of 5 (0.566 to 1.000) | 69,572 | 29.2 (26.5 to 43.0) | 0, 0 |
| | | `shared` | 5 of 5 (0.566 to 1.000) | 103,207 | 66.9 (45.2 to 76.7) | not applicable |
| | | `langspan_shared` | 5 of 5 (0.566 to 1.000) | 162,548 | 60.4 (53.0 to 116.4) | 4, 4 |

Every trial reached a correct result, after a repair where its combined
build failed. No session stopped or ended on a question, and Git refused no
merge in any arm.

## What this shows

- **In one shared checkout, LangSpan made no difference to whether the
  combined build passed.** `shared` passed 29 of 29 compared trials and
  `langspan_shared` 30 of 30, on all three families. In one checkout the
  changed `days_left` is in the file every session reads and runs its tests
  against, so a dependent sees the change without being told. The interface
  notices that made the difference with separate worktrees
  ([private_decision run](../k1-private-decision/README.md)) had nothing to
  add here.
- **LangSpan in one checkout cost more tokens than one checkout without it
  in five of six conditions.** Per accepted task it used 1.42 to 1.85 times
  `shared`'s tokens on `private_decision` and `discovered_change`, 1.57 times
  on `same_file_edits` at N = 5, and 0.74 times on `same_file_edits` at N = 2.
  Over all 30 trials each, it used 264,591 tokens per accepted task against
  182,492. Turns per session were about the same (19.9 against 18.9); each
  turn read more context (13,103 input-side tokens per turn against 9,364).
  That figure holds the LangSpan skill in the system prompt and its
  briefings (about 18 KB per trial, as `langspan status` counts them); the
  two were not measured apart.
- **Time to a correct result was mixed between the two one-checkout arms.**
  `langspan_shared`'s median was longer than `shared`'s in 2 conditions
  (`private_decision` and `discovered_change` at N = 2, by 8 and 19 s) and
  shorter in the other 4, by 5 to 22 s. Neither arm is consistently faster.
- **Held writes happened only in `same_file_edits`, and every one was saved.**
  LangSpan held 8 writes, 4 at each N, and in all 8 the same session's later
  write to that file was admitted. In that family no arm had a merge
  conflict or a failed combined build, `worktrees` included, so this run
  shows the hold working, not a failure it prevented.
- **With separate checkouts, LangSpan's notices still mattered.** `langspan`
  passed 29 of 30 combined builds; `worktrees` passed 0 of 20 on the two
  change families, each failure a semantic conflict, and 10 of 10 on
  `same_file_edits`. The one `langspan` failure (`private_decision`, N = 5,
  seed 4) was a dependent that got no interface notice and kept a call that
  does not fit the changed form; the repair fixed it.
- **Separate checkouts were the cheapest way to a correct result.**
  Worktrees alone, repair included, used the fewest tokens per accepted
  task in 5 of 6 conditions (103,001 over all its trials). `langspan` was
  next (134,346), and its time to a correct result was the shortest or close
  to it everywhere. Their times leave out the landing, which the driver
  does by merging; the one-checkout arms' times include each session's own
  commit and push.
- **Pushing to `main` from one checkout seldom collided.** `shared` had 2
  rejected pushes in 200 attempts, both at N = 5, and `langspan_shared` none
  in 232. Of the 130 `langspan land --apply` calls in `langspan_shared`, 14
  failed their test run on the combined tree and pushed nothing.

## What this does not show

- Three seeded families, five seeds per cell, one machine, one host and one
  model. A sample like this shows direction, not tail behaviour, and not
  how often real work has these conflicts.
- No run above five sessions. More sessions in one checkout means more
  writes to the same files, which is where holds act; that is untested here.
- Token figures are the host's own usage report. They are not a price, and
  cache reads are most of each figure.
- Time to all landed is `not all landed` in 5 of the 30 `langspan_shared`
  trials and 1 of the 30 `shared` trials. In each, one session's own push or
  landing never updated `main`, but every task was accepted on the final
  `main`: in one checkout, a peer's push or landing carried that session's
  commit.
- Duplicate work is not measured in the one-checkout arms (one tree holds
  every session's edits), and the stale-name measure is `unknown` in 7 of
  20 `langspan_shared` and 9 of 20 `shared` change-family trials: a
  committed file was not what the recorded `Write` and `Edit` calls left, as
  after a write through a shell command, or an `Edit` replaced text the
  replayed file did not hold.
- The `shared` arm's sessions push straight to `main`; nothing runs the
  tests first. Its combined build still passed, here.

## Where the extra context goes (#844)

Measured afterwards from the same records, with no new run.
`context_split.py` (see the [benchmark README](../../../benchmarks/coordination/README.md#where-the-extra-context-goes-in-one-checkout))
wrote [context-extract.json](context-extract.json), which holds only token
counts and byte sizes. [context-split.md](context-split.md) is generated
from it, unedited:

```sh
python3 benchmarks/coordination/context_split.py extract OUT/n2 OUT/n5 \
  --output docs/evidence/k1-shared-checkout/context-extract.json
python3 benchmarks/coordination/context_split.py report docs/evidence/k1-shared-checkout/context-extract.json \
  --output docs/evidence/k1-shared-checkout/context-split.md
```

The counts here are input-side tokens of the sessions only: input, cache
read and cache write, without output tokens or the repair session. They equal
each record's own run totals for all 60 trials. They are therefore lower than
the summary's tokens per accepted task, which count every kind.

- **The skill is the largest part: about half of the extra.** It costs
  2,561 tokens on every call, 40,002 per accepted task, which is 47.7% of the
  83,852 extra input-side tokens per task. That figure is the intercept of
  the first call's difference fitted over the 105 session pairs. Each pair is
  the same trial and session in both arms. The fit is the skill plus 0.338
  tokens per byte of the hook text the first call held. No pair is further
  than 39 tokens from it.
- **The briefings are about a quarter.** Lines about each peer session cost
  13.1%. The briefings' fixed header and footer lines, repeated in every
  briefing, cost 8.2%. The source index costs 3.5%, and interface and edit
  notices 1.5%. Hold reasons, which a session reads as a refused call's
  result, cost 2.8%.
- **The remainder is 22.6%.** It holds what the parts don't explain. Most of
  it is the 168 extra calls: `langspan_shared` sessions made 1,640 calls
  against `shared`'s 1,472.
- **Sessions ran few of the commands the skill describes.** Over 105
  sessions they ran `langspan commit` 265 times, `langspan status` 40 times,
  and `land-queue` and `brief` twice each.

Each text's cost assumes it stays in context for every later call. No
session here compacted its context, which would shorten that.

## Records

The run records, transcripts, hook logs and coordinator event logs stay local
with the operator. They hold the tasks' checkouts and the operator's paths.
`results.md` is generated from them and names no path. This document's
counts are read from the same records.
