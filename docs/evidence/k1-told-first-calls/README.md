# K1 rerun with the hold on called names: every dependent told first (#897)

[#881](https://github.com/Langspan/LangSpan.dev/issues/881) asks that no
dependent write against a changed interface before it is told. The
[first rerun](../k1-told-first/README.md) found 18 of 24 dependents told
first. All 6 misses wrote their module before any scan had listed it, so the
hold, which then covered listed files only, could not apply.
[#917](https://github.com/Langspan/LangSpan.dev/issues/917) also holds a
write whose own text calls a name that another session changed, listed or
not. This run repeats the same trials on a build with that change.

| | |
| --- | --- |
| Recorded | 30 Nov 2026, on one Mac (Apple M6, 12 cores, 16 GB), shared with other agents' builds |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | Release build of commit `a32d7bb5` (#917 on trunk `863618bd`), binary SHA-256 `c08c445b…` |
| Sign-in | The agents' own sign-in folder, not the owner's. No prompt was answered (`--permission-prompts none`) |
| Trials | 11 runs of the 10 trials, LangSpan arm only: N = 2 and N = 5, seeds 1 to 5. N = 2 seed 1 failed in setup and was run again (below) |

Commands, from the clone, with `LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the
sign-in folder:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 2 --seeds 1 2 3 4 5 --arms langspan --langspan LANGSPAN --output OUT/pd-n2
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 5 --seeds 1 2 3 4 5 --arms langspan --langspan LANGSPAN --output OUT/pd-n5
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 2 --seeds 1 --arms langspan --langspan LANGSPAN --output OUT/pd-n2-s1-again
python3 benchmarks/coordination/matrix.py report OUT/pd-n2 OUT/pd-n2-s1-again OUT/pd-n5 --output results.md
python3 -I -B benchmarks/coordination/told_first.py OUT/pd-n2 OUT/pd-n2-s1-again OUT/pd-n5
```

`told_first.py` is in Git history at commit
`cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

[results.md](results.md) is the matrix report, unedited.
[told-first.jsonl](told-first.jsonl) is the scorer's output, counted as in
the [first rerun](../k1-told-first/README.md#how-it-is-counted): one line per
trial with each session's timeline, then the totals.

## Result

| | First rerun (hold on listed files) | This run (and on called names) |
| --- | --- | --- |
| Dependents | 25 | 25 |
| Wrote a listed file after the change | 24 | 25 |
| Told before that write | 18 of 24 | **25 of 25** |
| Wrote only before the change (out of scope) | 1 | 0 |
| Refused calls from the hold | 12 | 18 |

| N | Trials | Told first | How told | Writes held (refused calls) |
| --- | --- | --- | --- | --- |
| 2 | 5 | 5 of 5 | 3 by the hold, 2 by a briefing | 3 |
| 5 | 5 | 20 of 20 | 15 by the hold, 5 by a briefing | 15 |

**The target of 100% is met in this run.** Of the 18 holds, 12 were of a
write to a file that no scan had listed when it was held, which only the
names the write calls could hold. The other 6 were of listed files.

The setup failure: N = 2 seed 1's first run stopped before any agent started,
when `langspan install` took over the harness's 30 s limit on the loaded
machine. Its record is kept in `results.md` as `setup_failed`, with no
sessions. The scorer now lists such a trial without sessions instead of
failing on its missing event log. The same seed then ran in full.

## What the agents did after being told

Being told is the measure here; using it is a separate question.

- Every combined build passed before repair (10 of 10 completed trials), and
  no trial needed a repair session. No session stopped or asked a question.
- In N = 5 seed 4, session 3 was held and told, wrote the old call on its
  next attempt, and fixed it 20 s later. The report counts it as one
  stale-name write admitted.
- Tokens and time: 0.27 to 0.32 million tokens per trial at N = 2 and 0.78 to
  1.04 million at N = 5, mostly cache reads, from the host's own usage report.
  Elapsed time per trial was 44 to 69 s.

## The live test

`tests/live/claude_interface_calls.rs` runs a real Claude Code session in a
repository where a peer has just changed `resize` to take two arguments. The
agent is asked to create `src/zoom.rs` with a call that passes one. No scan
can have listed a new file. [live-claude.txt](live-claude.txt) is its output
on the build above:

- The first `Write` was refused with the change: the old and new signatures,
  the peer's session and `src/zoom.rs`.
- The agent made the same `Write` again, as the prompt asked for exact
  content, and it was admitted. The write-time break check then alerted it.
- Its answer to the user said that the call no longer fits and proposed
  `crate::api::resize(2, 2)`.

```sh
CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --release \
  --test claude_interface_calls --run-ignored only --no-capture
```

## What this does not show

- One task family, built so that only the change itself carries the new form.
- One run per seed. The 25 of 25 is this sample, not a rate.
- Names are matched, not resolved: a call to another function with a changed
  function's name is held once too. These trials have no such name.
- It counts what reached the session before the write, not whether the model
  used it. One dependent wrote the old call after being told.
