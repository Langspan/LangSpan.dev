# K1 benchmark on Codex: the arms without LangSpan (#923)

Every earlier K1 run used Claude Code. This run checks that the driver's
Codex agent (`--agent codex`, [benchmark README](../../../benchmarks/coordination/README.md#codex-operator-started))
runs a whole trial under its limits: one trial each of `worktrees` and
`shared`, `private_decision`, N = 2, seed 1. Two trials are a check of the
harness, not a comparison; the comparison on Codex is
[#925](https://github.com/Langspan/LangSpan.dev/issues/925), after the
LangSpan arms ([#924](https://github.com/Langspan/LangSpan.dev/issues/924)).

[results.md](results.md) is the document `matrix.py report` wrote, unedited.
`trials/` keeps the matrix journal and, for each trial, its `record.json`,
`plan.json` (with each session's exact command line, `agent_commands`) and
every session's transcript, the repair session's included. In these files
the run's folder is written as `RUN` and the clone's as `CLONE`; nothing else
was changed.

| | |
| --- | --- |
| Recorded | 30 Nov 2026, on one Mac |
| Agent CLI, model | `codex-cli 0.172.0`, its default model (no `--model`; Codex's events don't name it) |
| Harness | A clean clone of trunk 45fd0d9f with this change applied, not yet committed (the records say `45fd0d9f…-dirty`) |
| Sign-in | The agents' own Codex sign-in folder, not the owner's, as `LANGSPAN_BENCH_CODEX_HOME`. Its `config.toml`, rules and hooks were not loaded |
| Permissions | Approvals `never`: no prompt was approved, and a call outside the permission profile failed |
| Trials | 2, both with a record: 4 sessions and 1 repair session |
| Failed, timed out or refused | None. Both records have status `succeeded`, and every tool check, the repair session's included, passed |

## Commands

From the clone, with `TMPDIR` set to a folder outside the run's output:

```sh
LANGSPAN_BENCH_CODEX_HOME=SIGN_IN_FOLDER python3 benchmarks/coordination/matrix.py run --agent codex \
  --families private_decision --sessions 2 --seeds 1 --arms worktrees shared --output RUN
python3 benchmarks/coordination/matrix.py report RUN --output results.md
```

## What it shows

| Trial | Combined build | Tasks accepted | Repair | Tokens, input / cache read / cache write / output | Push attempts |
| --- | --- | --- | --- | --- | --- |
| `worktrees` | failed | 1 of 2 | ran, passed | 32,683 / 135,040 / 0 / 1,492, and the repair 17,596 / 98,304 / 0 / 555 | not applicable |
| `shared` | passed | 2 of 2 | not needed | 41,991 / 391,680 / 0 / 2,829 | 3, none rejected |

- Each session ran `codex exec --json` with the command line in its
  `plan.json`: the profile writes only its checkout, the checkout's `.git`
  and, in `shared`, `origin.git`, and denies the other sessions' checkouts
  and the run's other repositories.
- The repair session committed in its worktree of the run's `repo`. A first
  run of this check showed it could not: Codex keeps a worktree's Git folder
  read-only unless the profile names it, so `repair_argv` now names it.
- One command failed with Git's `index.lock: File exists`: the two `shared`
  sessions committed in one checkout at once. That is the arm's contention,
  not a refusal.
- As on Claude Code, the `worktrees` dependent built against the old
  `days_left` and the combined build failed; the repair made it pass.
- Not measured on Codex: turns, duration, cost and refused calls, which its
  events don't report, and the stale-caller measure, which replays Claude
  Code's Write and Edit calls.
