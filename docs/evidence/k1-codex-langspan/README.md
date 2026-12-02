# K1 benchmark on Codex: the LangSpan arms (#924)

The [first Codex check](../k1-codex/README.md) ran the arms without
LangSpan. This one checks that the driver's Codex agent (`--agent codex`,
[benchmark README](../../../benchmarks/coordination/README.md#codex-operator-started))
runs the LangSpan arms under its limits, with LangSpan's hooks, skill and
coordinator: one trial each of `langspan` and `langspan_shared`,
`private_decision`, N = 2, seed 1. Two trials are a check of the harness, not
a comparison; the comparison on Codex is
[#925](https://github.com/Langspan/LangSpan.dev/issues/925).

[results.md](results.md) is the document `matrix.py report` wrote for the
second run, unedited. `trials/` keeps that run: the matrix journal and, for
each trial, its `record.json`, `plan.json` (with each session's exact command
line, `agent_commands`), every session's transcript, its hook log
(`hooks-sN.jsonl`: what each LangSpan hook received and said, and when) and
the coordinator's event log (`events.jsonl`).
`first-run/` keeps the first run the same way. In these files the run's
folder is written as `RUN`, the clone's as `CLONE`, the `langspan` binary's
path as `LANGSPAN`, the temporary folder as `TMP` and the sign-in folder as
`SIGN_IN_FOLDER`; nothing else was changed.

| | |
| --- | --- |
| Recorded | 30 Nov 2026, on one Mac |
| Agent CLI, model | `codex-cli 0.172.0`, its default model (no `--model`; Codex's events don't name it) |
| Harness | A clean clone of trunk 2df53f2b with this change applied, not yet committed (the records say `2df53f2b…-dirty`); a debug `langspan` built from that clone |
| Sign-in | The agents' own Codex sign-in folder, not the owner's, as `LANGSPAN_BENCH_CODEX_HOME`. Its `config.toml` and rules were not loaded, and its hooks did not run |
| Permissions | Approvals `never`: no prompt was approved, and a call outside the permission profile failed |
| Trials | 2 per run, 2 runs, all with a record: 8 sessions, no repair needed |
| Failed, timed out or refused | None. Every record has status `succeeded`, and every tool check passed |

## Commands

From the clone, with `TMPDIR` set to a folder outside the run's output:

```sh
LANGSPAN_BENCH_CODEX_HOME=SIGN_IN_FOLDER python3 benchmarks/coordination/matrix.py run --agent codex \
  --families private_decision --sessions 2 --seeds 1 --arms langspan langspan_shared \
  --langspan LANGSPAN --output RUN
python3 benchmarks/coordination/matrix.py report RUN --output results.md
```

## What it shows

Second run (`trials/`):

| Trial | Combined build | Tasks accepted | Tokens, input / cache read / cache write / output | Briefed sessions | Interface notices | Notice before the dependent's first write | Pushes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `langspan` | passed | 2 of 2 | 43,459 / 588,544 / 0 / 3,094 | 2 of 2 | 0 | no | not applicable |
| `langspan_shared` | passed | 2 of 2 | 43,128 / 750,848 / 0 / 2,631 | 2 of 2 | 1, to the dependent | no | 3 attempts, none rejected; 1 routed to landing |

- **LangSpan's hooks ran in every session, and only they did.** Each hook
  log opens with the session-start reply naming the session's LangSpan ID
  (`codex.` and the thread ID in its transcript) and the prompt-time
  briefing naming the other session and its task. The sign-in folder holds
  LangSpan's user-level hooks for another coordinator; none of them ran,
  and that coordinator's status lists no benchmark session.
- **The record maps each `codex.` session to its benchmark session**, so
  the hook logs split per session and refusals, notices and
  `notice_before_write` are counted per session: 2 sessions registered and
  no refusal in each trial.
- **In `langspan`** the sessions are worktrees of one repository. Codex runs
  only the main checkout's hooks there; LangSpan's hook put each session in
  its own worktree's workspace (`bench-s1`, `bench-s2`) from that
  worktree's install, as the coordinator's `session_registered` events
  show.
- **In `langspan_shared`** session 1's `git push origin main` was refused
  and routed to `langspan land`. Its first landing ran the check on the
  combined tree, which failed, and landed nothing; the next one landed.
  Session 2's push found `origin main` already holding its commit.
- Not measured on Codex: turns, duration, cost and refused calls, which its
  events don't report, and the stale-caller measure, which replays Claude
  Code's Write and Edit calls.

## The first run

`first-run/` ran the same two trials with an earlier version of this
change. Both trials succeeded, and it found two defects, fixed before the
second run:

- `langspan land` makes its temporary checkout in the temporary folder,
  which the profile left unwritable. Both `langspan_shared` sessions' first
  landing failed with "Git could not create a temporary checkout of the
  combined result"; each then set `TMPDIR` to a folder under `.git` itself
  and landed. Each LangSpan-arm session now has its own temporary folder,
  writable by it and denied to the others.
- `notice_before_write` was not measured (`null`), because Codex writes a
  file with `apply_patch`, whose hook input names the file inside the
  patch. The hook log now keeps the files a patch names, and the measure
  reads them.

## Recheck on 2 December 2026

The same two trials ran on trunk `a2f64149` with the restored driver
before its commit `31e91b04`. The driver recorded the installed hook
hashes and skill before starting the agents. Codex 0.172.0 used the
dedicated agent sign-in. Both trials passed their integrated tests, all
four tasks were accepted, and all four sessions passed their tool checks.
Each session received a LangSpan briefing at prompt time. The shared
checkout's hooks routed both sessions' pushes to landing.

[Current-trunk evidence](current-trunk.jsonl) contains both trial records
and the native hook entries for session start, prompt-time briefings and
push routing. Each line names its source file. Local paths use the same
placeholders as the November evidence.

[Two further trials](packed-refs-recheck.jsonl) checked the narrower Git
write permissions in `e428b293`. The worktree trial began just before
that commit and recorded `bbd544c4-dirty`; the shared-checkout trial
recorded `e428b293`. Both passed their integrated tests. All four tasks
were accepted, all four tool checks passed and all four hook logs show
prompt-time briefings. The shared-checkout guard routed a push to landing.
