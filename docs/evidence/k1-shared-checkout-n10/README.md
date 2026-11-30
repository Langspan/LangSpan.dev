# K1 benchmark: one shared checkout at 10 sessions (#841)

The [shared-checkout run](../k1-shared-checkout/README.md) measured two and
five sessions. [ADR 0046](../../adr/0046-shared-checkout-by-default.md) makes
one checkout the default and lists larger counts as unmeasured. This run
repeats the same four arms at N = 10, the harness's largest count
(`tasks.SESSION_COUNTS`), on the same three families. It does not measure 16
or more sessions.

Every trial the matrix started is in [results.md](results.md), the document
`matrix.py report` wrote, unedited. The arms are described in the
[earlier README](../k1-shared-checkout/README.md#k1-benchmark-one-shared-checkout-the-mode-langspan-ships-172).

| | |
| --- | --- |
| Recorded | 30 Nov 2026, on one Mac |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | A release build from a clean clone of trunk 7a7a57da, binary SHA-256 `6f188142…` |
| Sign-in | The agents' own sign-in folder, not the owner's |
| Permissions | `--permission-mode default --permission-prompts none`: nobody answered a prompt |
| Families | `private_decision`, `discovered_change`, `same_file_edits` |
| Trials | 60: 3 families, N = 10, seeds 1 to 5, four arms, all with status `succeeded` |
| Rerun | `same_file_edits`, seed 4, `langspan` was cut off with no record when my tool session stopped the matrix. The matrix never repeats a trial whose directory exists, so I ran that one trial again with the same command and a new output directory (passed, 10 of 10 tasks, 44.7 s). `results.md` lists the cut-off trial under "No record" and the rerun in its table |

## Commands

From the clean clone, after `cargo build --release --locked`:

```sh
LANGSPAN_BENCH_CLAUDE_CONFIG_DIR=SIGN_IN_FOLDER python3 benchmarks/coordination/matrix.py run \
  --agent claude --families private_decision discovered_change same_file_edits \
  --sessions 10 --seeds 1 2 3 4 5 \
  --arms worktrees langspan shared langspan_shared \
  --langspan target/release/langspan --output OUT
python3 benchmarks/coordination/matrix.py report OUT --output results.md
```

## Summary

Combined build passed before any repair, tokens per accepted task (every kind,
repair included), and the median time to a correct result with its range in
seconds. Each cell is 5 trials.

| Family | Arm | Combined build passed | Tokens per accepted task | Time to a correct result (s) |
| --- | --- | --- | --- | --- |
| `private_decision` | `worktrees` | 0 of 5 | 95,975 | 103.5 (86.3 to 105.8) |
| | `langspan` | 4 of 5 | 225,106 | 70.6 (66.9 to 176.9) |
| | `shared` | 5 of 5 | 182,492 | 111.2 (63.1 to 125.5) |
| | `langspan_shared` | 5 of 5 | 327,102 | 89.2 (78.9 to 116.4) |
| `discovered_change` | `worktrees` | 0 of 5 | 107,602 | 106.0 (103.5 to 125.7) |
| | `langspan` | 4 of 5 | 215,219 | 82.7 (79.2 to 147.7) |
| | `shared` | 5 of 5 | 219,317 | 117.7 (95.9 to 174.7) |
| | `langspan_shared` | 5 of 5 | 376,885 | 102.1 (85.3 to 158.6) |
| `same_file_edits` | `worktrees` | 5 of 5 | 69,983 | 45.2 (33.7 to 55.3) |
| | `langspan` | 5 of 5 | 114,368 | 49.8 (44.7 to 95.6) |
| | `shared` | 4 of 5 | 101,591 | 88.2 (61.6 to 99.3) |
| | `langspan_shared` | 5 of 5 | 185,231 | 89.4 (59.0 to 106.4) |

## What this shows

- **The N = 5 pattern held at N = 10 for the build.** Without coordination in
  separate checkouts, `private_decision` and `discovered_change` failed the
  combined build in 10 of 10 trials (each accepted 1 of 10 tasks before
  repair); with LangSpan's briefings 8 of 10 passed, and in one
  shared checkout 10 of 10 passed with or without LangSpan. A repair session
  fixed every failed build.
- **LangSpan did not make the shared checkout cheaper or faster here.**
  `langspan_shared` cost more tokens per accepted task than `shared` in all
  three families (327,102 against 182,492; 376,885 against 219,317; 185,231
  against 101,591) and its median time to a correct result was shorter in
  `private_decision` and `discovered_change` (89.2 against 111.2 s; 102.1
  against 117.7 s) but equal within the range in `same_file_edits` (89.4
  against 88.2 s). Five trials per cell do not separate these medians.
- **The one shared-arm build failure was in `shared`.** In
  `same_file_edits` seed 4 the `shared` arm accepted 9 of 10 tasks and needed
  a repair; `langspan_shared` passed all five of its trials. This is one
  trial, not a rate.
- **Holds acted only in `same_file_edits`**, as at N = 5: 5 writes held across
  the 5 `langspan_shared` trials, each saved after a hold. In the other two
  families `langspan_shared` held no write at N = 10 either, so the
  prediction that holds grow with N is not supported on these families.
- **Pushing to `main` cost the `shared` arm retries and cost
  `langspan_shared` none.** `shared` had push rejections in
  `discovered_change` (6) and `same_file_edits` (4); `langspan_shared` had 0
  rejections in all three families.
- **`langspan_shared` has `not all landed` in some trials** (the report's
  "All landed after" column). Every such trial still accepted 10 of 10 tasks
  and passed its build. I did not look into why the column is empty there.

## What it doesn't show

- Five seeds per cell, one model, one machine, one family of small
  fixtures. Intervals in [results.md](results.md) are wide.
- 16 or more sessions. ADR 0046's condition for revisiting names that count;
  this run stops at 10.
- The stale-name admission columns for the shared arms read `unknown`, so
  this run says nothing about stale-name writes in one checkout.
- Each trial ran 10 sessions at once on one machine, so elapsed times include
  whatever contention that causes; a smaller run has less of it.
