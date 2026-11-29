# K1 coordination benchmark: worktrees alone, awareness only and LangSpan (#172)

This was the first live run of the coordination benchmark
([`benchmarks/coordination/`](../../../benchmarks/coordination/README.md)) on
29 Nov 2026. It used real Claude Code sessions on one Mac, with two task
families at N = 2 and N = 5, seeds 1 to 5, under the three compared
conditions, plus the cross-machine arm at N = 2. Every trial the matrix
started is in [results.md](results.md), the document `matrix.py report`
wrote, unedited.

| | |
| --- | --- |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | Commit efcd8097, a release build of that commit from a clean clone (binary SHA-256 `6d3824d9…`) |
| Sign-in | The agents' own sign-in folder, not the owner's. Each session's command line keeps its user-level settings, skills, commands and MCP servers out (efcd8097), and every session's tool check passed: no skill, command, MCP server or plugin other than the host's built-in ones. The operator's own coordinator registered no benchmark session |
| Permissions | `--permission-mode default --permission-prompts none`: nobody answered a prompt, so any call outside the allowed list was refused |
| Trials | 65, all with a record: 30 `discovered_change`, 30 `rename_vs_new_caller`, 5 `langspan_remote`. 220 sessions and 22 repair sessions |
| Failed, timed out or refused | None. All 65 records have status `succeeded`; a failed combined build is a result, not a failed trial |

## Commands

From a clean clone of trunk at efcd8097, after `cargo build --release --locked`,
with `LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the sign-in folder:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude --families discovered_change \
  --sessions 2 5 --seeds 1 2 3 4 5 --langspan target/release/langspan --output OUT/stage1
python3 benchmarks/coordination/matrix.py run --agent claude --families rename_vs_new_caller \
  --sessions 2 5 --seeds 1 2 3 4 5 --langspan target/release/langspan --output OUT/stage2
python3 benchmarks/coordination/matrix.py run --agent claude --families discovered_change \
  --sessions 2 --seeds 1 2 3 4 5 --arms langspan_remote --langspan target/release/langspan --output OUT/stage3
python3 benchmarks/coordination/matrix.py report OUT/stage1 OUT/stage2 OUT/stage3 --output results.md
```

Stages 1 and 2 ran at the same time, so up to ten sessions ran at once; stage 3
began as stage 1 finished its last trial. Elapsed times include that load
equally for every arm.

## Summary per arm

Both families and both N together. Per family and N, with intervals, see
[results.md](results.md#conditions).

| Arm | Trials | Combined build passed before repair | Trials with a semantic conflict | Semantic conflicts | Merges Git refused | Duplicate work | Correct after repair | Tokens per trial, all four counts, run and repair | Elapsed per trial (s), mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `worktrees` | 20 | 0 of 20 (0.000 to 0.161) | 20 | 50 | 0 | 0 | 20 of 20 | 406,520 | 38.7 |
| `awareness_only` | 20 | 20 of 20 (0.839 to 1.000) | 0 | 0 | 0 | 0 | 20 of 20, no repair | 314,423 | 39.5 |
| `langspan` | 20 | 20 of 20 (0.839 to 1.000) | 0 | 0 | 0 | 0 | 20 of 20, no repair | 532,186 | 51.3 |
| `langspan_remote`, N = 2 | 5 | 3 of 5 (0.231 to 0.882) | 2 | 2 | 0 | 0 | 5 of 5 | 530,957 | 77.8 |

Intervals are Wilson 95%. No session stopped or ended on a question. Tokens
are the host's own usage report: input, cache read, cache write and output,
summed; cache reads are most of each figure.

## What this shows

- **Worktrees alone failed every time.** Every combined build failed before
  repair, each with at least one semantic conflict: Git merged the branches
  cleanly, and the merged code still called the old form of the changed
  name. A repair session fixed each one.
- **On these two families, knowing about peers was enough.** Awareness only
  and LangSpan both passed 20 of 20. The awareness text names each peer and
  gives its whole task, and each dependent's task says to call the new form
  if another session changes it. That one line of text was enough for every
  session to reconcile.
- **LangSpan cost more than plain awareness and gave no measured gain on
  these families.** It used about 1.7 times the tokens of awareness only and
  took about 30% longer per trial. It held no write and refused none. In
  every `discovered_change` trial it put at least one interface notice in a
  session's context, usually after the dependent's first write to a file its
  task owns: 3 of 25 dependents, at N = 2 and N = 5 together, were told
  before that write. Sessions in the LangSpan arm also tried to read a
  peer's checkout more often, and were refused (97 calls in 20 trials,
  against 18 under awareness only and 89 under worktrees). Under ADR 0017's
  rule, this run does not justify a larger coordination feature.
- **The cross-machine arm exchanged state, but no interface notice reached a
  session.** Each participant published to and read from the shared Git
  remote in every trial (6 to 10 publications observed per participant). In
  none of the five did LangSpan place an interface notice in either
  session's context, and in 2 of 5 a stale caller merged and needed repair.
  It is no worse than worktrees alone, which failed 5 of 5 at the same N.
  The cause is the transport's design, not a lost message (see below).

## Why no interface notice crossed the remote

The event logs of all five `langspan_remote` trials show the same thing.
The changer's own coordinator recorded the signature change once per trial
(`interface_changed`: `def days_left(day)` became
`def days_left(day, today)`). The changer was on `mB` in three trials and on
`mA` in two. The other participant's coordinator recorded none. At N = 2 each participant has one session, so
the coordinator that saw the change had no other session to tell, and the
one with the dependent had nothing to tell it.

What crosses is the payload
[ADR 0006](../../adr/0006-remote-awareness-through-git-refs.md#decision)
defines: per session, its host, branch, task line and up to eight paths
being edited and eight recently edited. It holds no signature, by that
decision. The changer's publications carried `shelf/dates.py` among its
recent paths, and every publication but the last, sent after the session
ended, carried its task line. So the dependent could learn only that the
changer had edited the file, not what changed in it.

Carrying interface changes across machines would change ADR 0006's
payload. That is a coordination feature
[ADR 0017](../../adr/0017-large-coordination-features-wait-for-measurement.md)
holds until a run shows the problem it solves. This run shows the gap at
N = 2 on one family. It does not show that closing it would help:
awareness only, on one machine, passed the same family at N = 2 with the
same seeds.

## What this does not show

- No advantage for LangSpan over plain awareness. The families seed one
  conflict that a single sentence of peer context resolves. A family where
  the conflict appears only while the work is under way, which no list of
  tasks could predict, is still needed to separate the two. A later run of
  such a family, `private_decision`, is in
  [k1-private-decision](../k1-private-decision/README.md).
- Stale-name writes admitted are `unknown` for 3 of 10 `discovered_change`
  trials in the `langspan` arm and 1 of 5 in `langspan_remote`. In those
  trials a session committed a test file whose content was not what its
  recorded `Write` and `Edit` calls left, so the replay does not count it.
  `rename_vs_new_caller` does not measure that count.
- Two of the issue's task families, duplicate pickup and concurrent edits to
  one file, were not run. Their seeded tasks and oracles
  (`duplicate_pickup`, `same_file_edits`) were added after this run, in
  8000f253, and have only had stand-in dry runs. Duplicate work was counted
  in every trial here (none found).
- The cross-machine arm ran both participants on one Mac, each with its own
  coordinator, state directory and clone, sharing one bare Git remote. It is
  not a run across two physical machines.
- Five seeds per cell. A small sample like this shows direction, not tail
  behaviour.

## Earlier partial pass

An earlier session started the same stage 1 on 28 Nov with LangSpan
bf663f74, a separate clean sign-in folder and the same host version. It
finished three trials of `discovered_change` at N = 2, seed 1, then stopped
at seed 2 without writing a record. Results: `worktrees` failed its combined
build with one semantic conflict and passed after repair; `awareness_only`
and `langspan` passed. Those trials are not in the tables above.

## Records

The run records, transcripts, hook logs and coordinator event logs stay local
with the operator. They hold the tasks' checkouts and the operator's paths.
`results.md` is generated from them and names no path. This document's counts
are read from the same records.
