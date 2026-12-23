# K1 benchmark: rework tokens per refusal outcome (#847)

Issue #80 shows people an estimate of the rework LangSpan's refusals
avoided, but only from a retained measurement. This run is that
measurement. It pairs two arms of the coordination benchmark
([`benchmarks/coordination/`](../../../benchmarks/coordination/README.md#rework-per-refusal-outcome))
by seed on real Claude Code sessions. For each refusal, it records how the
coordinator settled it (H9), and the tokens each trial's repair round spent.
[`rework-v1.json`](../../../benchmarks/coordination/results/rework-v1.json)
holds the figures, and `langspan today` will read them.

| | |
| --- | --- |
| Recorded | 30 Nov 2026 (UTC), on one Mac |
| Hardware | Apple M6, 12 cores, 16 GB, macOS 27.2 |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | A release build from a clean clone of trunk 1b10da8e, binary SHA-256 `0f31f69a…` |
| Sign-in | The agents' own sign-in folder, not the owner's. Every session's tool check passed |
| Permissions | `--permission-mode default --permission-prompts none`: nobody answered a prompt, so any call outside the allowed list was refused |
| Family | `same_file_edits` at N = 2: two sessions each change a different function of `shelf/labels.py`. Of the families, it is the one where LangSpan refuses writes ([shared-checkout run](../k1-shared-checkout/README.md)) |
| Arms | `worktrees` (a clone each, no coordination) and `langspan_shared` (one checkout, LangSpan's default mode). The `langspan` arm, a worktree each, was left out: in separate worktrees LangSpan refused no write in this family in the earlier run, so it has no outcome to measure |
| Trials | 20, seeds 1 to 10 for each arm, every one with its record in [`trials/`](trials/) |
| Failed, timed out or refused | None. All 20 records have status `succeeded` |

## Commands

From the clean clone, after `cargo build --release --locked`, with
`LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the sign-in folder:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude --families same_file_edits \
  --sessions 2 --seeds 1 2 3 4 5 6 7 8 9 10 --arms worktrees langspan_shared \
  --langspan target/release/langspan --output OUT
python3 benchmarks/coordination/matrix.py report OUT --output results.md
python3 benchmarks/coordination/rework.py OUT --hardware "Apple M6, 12 cores, 16 GB, macOS 27.2" \
  --evidence docs/evidence/k1-rework --output benchmarks/coordination/results/rework-v1.json
```

`rework.py` is in Git history at commit
`cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The trials ran one at a time. [results.md](results.md) is the document
`matrix.py report` wrote, unedited. `trials/` keeps each trial's
`record.json` and the matrix journal. The transcripts, hook logs and
repositories stayed on the machine.

## Every trial

Tokens are the host's own usage report for the trial's sessions (input,
cache read, cache write and output, summed). No trial needed a repair round.

| Seed | `worktrees`: build passed, tokens, elapsed (s) | `langspan_shared`: build passed, tokens, elapsed (s) | Refusals, settled as |
| --- | --- | --- | --- |
| 1 | yes, 122,214, 27.8 | yes, 240,597, 38.9 | 1, `adapted` |
| 2 | yes, 128,813, 24.8 | yes, 243,827, 37.8 | none |
| 3 | yes, 129,028, 26.2 | yes, 235,835, 41.9 | 1, `adapted` |
| 4 | yes, 139,171, 28.3 | yes, 229,369, 42.0 | 1, `adapted` |
| 5 | yes, 135,215, 32.3 | yes, 207,470, 40.2 | 1, `adapted` |
| 6 | yes, 140,033, 25.6 | yes, 248,113, 39.3 | 1, `adapted` |
| 7 | yes, 139,386, 27.4 | yes, 221,786, 33.7 | 1, `adapted` |
| 8 | yes, 136,645, 26.7 | yes, 401,163, 61.3 | 1, `adapted` |
| 9 | yes, 124,680, 23.2 | yes, 203,562, 37.0 | 1, `adapted` |
| 10 | yes, 127,236, 29.7 | yes, 284,500, 46.4 | 1, `adapted` |

Each refusal was `stale_base` on `shelf/labels.py`: a session's write was
held because the peer had changed the file since the session read it. In
all 9, the same session's later write to the file was admitted, and the
coordinator settled the refusal `adapted`: the session reported a read of
the file before that write, or wrote it with a call that differed from the
refused one.

## The figure

| Host | n per arm | Adapted refusals | Repair tokens per trial, `langspan_shared` | Repair tokens per trial, `worktrees` | `avoided_per_adapted` |
| --- | --- | --- | --- | --- | --- |
| `claude-code` | 10 | 9 | 0 | 0 | 0 |

`avoided_per_adapted` is the worktrees arm's mean repair tokens minus the
LangSpan arm's, times the LangSpan arm's trials, over its adapted refusals.
It is a difference of group means. It does not measure what any one
refusal saved.

## What this shows

- **On this family, the refusals avoided no measured rework.** Both arms
  passed all 10 combined builds without repair, so both spent zero repair
  tokens, and the figure is 0. In separate clones, Git merged the two
  sessions' changes to `shelf/labels.py` cleanly. What a refused stale write
  would have done in one checkout without LangSpan was not measured: this
  run has no `shared` arm, and the repair round does not count a session's
  own corrective edits. So the run cannot show what a refusal prevented.
- **No refusal stalled a session.** Each of the 9 was followed by an
  admitted write of the same file, and no session stopped or asked a
  question.
- **One checkout with LangSpan cost more.** `langspan_shared` used 251,622
  tokens per trial against 132,242 for `worktrees`, and took 41.9 s per trial
  against 27.2 s. Its sessions also commit and land their own work, which
  the worktrees arm leaves to the driver's merge.

## What this does not show

- Any saving. The figure is 0 here, so `langspan today` has nothing to
  report as rework avoided for Claude Code. A family whose worktrees arm
  needs repair, and whose LangSpan arm still refuses writes, is needed
  before the figure can be larger than 0.
- Codex, or any host but Claude Code. The file names only `claude-code`, so
  another host gets no estimate.
- Behaviour at N = 5, or on another machine. n = 10 per arm on one family
  is a small sample, and nothing here generalises it.
