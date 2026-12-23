# K1 rerun: dependents told before their first write after a change (#897)

[#881](https://github.com/Langspan/LangSpan.dev/issues/881) asks that no
dependent write against a changed interface before it is told. This run
repeats the LangSpan arm of the [`private_decision`
run](../k1-private-decision/README.md) on a build with the hold from #894 and
the notice fix from #895. It counts, for each dependent, whether it was told
of the change before its first write to a file the change lists.

| | |
| --- | --- |
| Recorded | 30 Nov 2026, on one Mac (Apple M6, 12 cores, 16 GB) |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | Release build of trunk `c17db340`, binary SHA-256 `fe542801…`. The records say `-dirty`: the benchmark files of #896 were copied into the clone after the build |
| Sign-in | The agents' own sign-in folder, not the owner's. No prompt was answered (`--permission-prompts none`) |
| Trials | 10, LangSpan arm only: N = 2 and N = 5, seeds 1 to 5, both stages at once. All 10 succeeded |

Commands, from the clone, with `LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the
sign-in folder:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 2 --seeds 1 2 3 4 5 --arms langspan --langspan target/release/langspan --output OUT/pd-n2
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 5 --seeds 1 2 3 4 5 --arms langspan --langspan target/release/langspan --output OUT/pd-n5
python3 benchmarks/coordination/matrix.py report OUT/pd-n2 OUT/pd-n5 --output results.md
python3 -I -B benchmarks/coordination/told_first.py OUT/pd-n2 OUT/pd-n5
```

`told_first.py` is in Git history at commit
`cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

[results.md](results.md) is the matrix report, unedited.
[told-first.jsonl](told-first.jsonl) is the scorer's output: one line per
trial with each session's timeline (the change's event number, the told
record and its `via`, and the write's), then the totals.

## How it is counted

`told_first.py` reads each
trial's coordinator event log in order. A change lists the files of its
worktree that mention a changed name, and the files each other worktree's scan
finds. A file listed at any time counts, so a write made before its worktree's
scan found it is a miss, not out of scope. A dependent is told first when a
told record for the change (a briefing, a between-step notice, the hold at
admission, or an alert from an earlier write) comes before the lease of its
first write to a listed file after the change.

## Result

| | Before #881 ([private_decision](../k1-private-decision/README.md)) | This run |
| --- | --- | --- |
| Dependents | 25 | 25 |
| Wrote a listed file after the change | not counted apart | 24 |
| Told before that write | 5 of 25, all writes counted | 18 of 24 |
| Wrote only before the change (out of scope) | not counted apart | 1 |

| N | Trials | Told first | How told | Writes held (refused calls) |
| --- | --- | --- | --- | --- |
| 2 | 5 | 5 of 5 | 3 by the hold, 2 by a briefing | 3 |
| 5 | 5 | 13 of 19 | 9 by the hold, 4 by a briefing | 9 |

**The target of 100% is not met.** All 6 misses come from two N = 5 trials
(seed 2: 2 of 4 dependents; seed 5: all 4). Each was the same kind:

- The dependent wrote its module after the change, but before the scan of its
  own worktree had listed that file. The listing came 4 to 94 coordinator
  events after the write. The hold covers only listed files, so the write was
  admitted.
- In 4 of the 6, the break check at the write found the stale call and
  alerted. It runs after the lease is granted, and an alert never refuses.
- In the other 2, the dependent wrote `days_left(day, today)` against the new
  `days_left(day, *, on)`. The break check compares argument counts only, so a
  keyword-only parameter given by position looked like it fit, and nothing was
  said at the write.

[#917](https://github.com/Langspan/LangSpan.dev/issues/917) closes this gap.
It holds, before admission, a write whose own content calls a changed name of
a change the session was not told of, whether or not the call fits and
whether or not the file is listed yet. [The rerun after
it](../k1-told-first-calls/README.md) counts 25 of 25 told first.

## Repair, relay and cost

Delivery is one measure; the [mission](../../mission.md#what-success-means)
asks for these separately.

- **Repair:** every combined build passed before repair (10 of 10), and no
  trial needed a repair session. The 6 misses were fixed by the dependents
  themselves after a later briefing; the oracle found no semantic conflict
  in any trial.
- **Manual relay:** none. No person took part in a trial.
- **Refused calls from the hold:** 12 in all, one per dependent held, across
  35 sessions. No session stopped or asked a question.
- **Tokens and time:** 0.29 to 0.37 million tokens per trial at N = 2 and 0.83
  to 1.10 million at N = 5, mostly cache reads, from the host's own usage
  report. Elapsed time per trial was 46 to 77 s.

## What this does not show

- One task family, built so that only the change itself carries the new form.
- It counts what reached the session's context before the write, not whether
  the model used it. The trials' combined builds passing is the outcome
  measure here, and that already held at 10 of 10 before #881.
- With no other arm, it makes no claim about repair or relay compared with
  working without LangSpan; the earlier run holds that comparison.
