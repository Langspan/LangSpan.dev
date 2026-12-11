# Hot-path latency (issue #762)

Every tool call an agent makes runs a LangSpan hook, and the hook asks the
coordinator. This file records how long those paths take, what costs the
time, and the factor each change reached. The 100x target of issue #762 is
not reached. This file lands the benchmark and the baseline. The factors
below come from experimental builds that aren't landed: repeated runs didn't
show them above the machine's load.

## Method

[`tests/hot_path_bench/bench.rs`](../../../tests/hot_path_bench/bench.rs) builds
a Git repository of 20,000 committed files with 300 of them changed, starts a
real coordinator, and has 20 peer sessions each hold an edit. It then times
each path as one real child process, from spawn to exit:

- `process_floor`: `langspan --version`, the cost of starting the process.
- `prompt`: a Claude Code `UserPromptSubmit`, the briefing each turn starts with.
- `read`: a completed `Read`, which records the version read.
- `write_check`: a `PreToolUse` `Write` on a clean file, the admission check.
- `write_done`: the `PostToolUse` that completes that admission.
- `status`: `langspan status`.
- `status_mine`: `langspan status --mine` for one session.

The harness checks each hook reply's coverage, so a path that stops reaching
the coordinator fails the run. A hook past its 1.5 s budget counts as a
timeout, and its time stays in the samples. Given `--langspan` more than once,
it runs each build against its own repository and coordinator and alternates
their samples, so each build runs under the same machine load.

Run it with a release build. The flags are read from
`LANGSPAN_HOT_PATH_BENCH`; `--base` defaults to a short scratch directory, and
`--out FILE` also writes the report to a file. The runs below used the same
benchmark as a Python script, `benchmarks/hot-path/bench.py`, until December 2026.

```sh
LANGSPAN_HOT_PATH_BENCH='--langspan target/release/langspan --samples 40' \
  cargo nextest run --test hot_path_bench --run-ignored only --no-capture hot_path_at_full_size
```

## Hardware and load

Apple M6, 12 cores, 16 GB, macOS 27.2, Git 2.56.0. The runs shared the
machine with about ten agent sessions building and testing this repository.
The load average was 14 during the paired run. Process start alone took
10.6 ms at the median and 139 ms at p99 then, against 3.4 to 6 ms when the
machine was quieter. The tails below measure that load as much as LangSpan.

## Baseline

Commit `7da1ae06`, release build, 30 samples, one build alone, 29 November
2026:

| Path | p50 ms | p99 ms |
| --- | ---: | ---: |
| `process_floor` | 6.0 | 25.1 |
| `prompt` | 131.1 | 431.5 |
| `read` | 40.3 | 411.8 |
| `write_check` | 41.0 | 298.5 |
| `write_done` | 40.3 | 351.7 |
| `status` | 7.3 | 12.4 |
| `status_mine` | 114.6 | 201.5 |

## Where the time goes

Measured with a build that logged each step's time, with `sample` on the
coordinator, and with a logging `git` on `PATH`:

- Each hook makes three to six sequential requests to the coordinator. Each
  request that writes commits a receipt with `synchronous=FULL`
  ([ADR 0001](../../adr/0001-local-coordination.md)). On a quiet disk a
  commit's fsync took 0.2 to 3 ms. While other processes wrote to the same
  disk, it averaged 40 to 82 ms and reached 1.4 s. These fsyncs make up most of
  the p99. `WorkspaceRegister` goes with every hook under a new request ID,
  so it commits a receipt every time.
- On macOS the hook found its host process with `/bin/ps` over every process
  of the user, 15 to 20 ms, after the coordinator answered.
- At each prompt the upstream-changes section ran up to five `git` processes
  to find the target branch, at 5 to 12 ms each.
- `status --mine` ran its three Git reads (the diff against `HEAD`, the
  untracked files and the staged paths) one after another.
- In the coordinator, cloning the state for a commit took 0.02 ms, and the
  coordinator's own requests answered in under 1 ms when the disk was quiet.

## Experiments, not landed

No change to the hook or coordinator is landed yet. The paired run alternated three builds, 40 samples each, on 29 November 2026
([raw results](paired-2026-11-29.json)):

- `base`: commit `7da1ae06`.
- `l1`: the host process lookup starts when the hook process starts, on its
  own thread, and overlaps reading the event and the coordinator's answers.
- `l3`: `l1`, plus one `git for-each-ref` for the three target branches at a
  prompt (two Git processes instead of up to five), plus the three Git reads
  of `status --mine` run at the same time.

| Path | base p50 | l3 p50 | p50 factor | base p99 | l3 p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `prompt` | 122.7 | 107.2 | 1.14x | 1532.0 | 1506.8 |
| `read` | 67.6 | 48.7 | 1.39x | 1624.9 | 6830.6 |
| `write_check` | 77.6 | 39.0 | 1.99x | 551.1 | 4414.5 |
| `write_done` | 64.9 | 69.6 | 0.93x | 693.9 | 1510.1 |
| `status` | 18.2 | 17.0 | 1.07x | 405.9 | 149.5 |
| `status_mine` | 132.5 | 97.6 | 1.36x | 385.3 | 579.9 |

The p99 values come from one or two samples each, and they moved with load
spikes, not with the build. Timeouts per 40 samples: `prompt` 2 (base) and 4
(l3), `read` 0 and 3, `write_check` 0 and 2. The run does not show the tails
improving.

## Repeat runs, 30 November 2026

The same `base` and `l3` changes were rebuilt on trunk `62c698b1` and run
again as four paired runs of 40 to 60 samples
([raw results](paired-2026-11-30.json)). The p50 factor of `l3` over `base`:

| Path | A | B | C | D |
| --- | ---: | ---: | ---: | ---: |
| `prompt` | 0.90x | 1.06x | 1.46x | 1.39x |
| `read` | 1.16x | 0.96x | 1.18x | 2.91x |
| `write_check` | 0.98x | 0.89x | 1.28x | 1.53x |
| `write_done` | 1.35x | 0.91x | 1.65x | 1.12x |
| `status` | 0.96x | 0.94x | 0.90x | 1.72x |
| `status_mine` | 1.49x | 1.47x | 0.90x | 1.71x |

Runs A and B had a load average of 3 to 6, run C fell from 29 to 9, and run D
hit a disk stall: p99 up to 48 s and 10 to 14 timeouts per hook path in each
build. Runs A and D put `l3` first, B and C put `base` first.

No path gains in every run. The `base` p50 of one path moved up to 3x between
runs (`prompt`: 159 ms to 487 ms), more than any cut changes it. On this
machine, shared with about ten agent sessions, the benchmark can't separate
these cuts from the load, so none of them is landed. Settling them needs a
quiet host, or a counted measure (Git processes per prompt, host lookups per
hook) in place of time.

## What is left

- The fsync per request under disk load is the largest remaining cost. A
  hook's requests could commit in one transaction, keeping each request's
  receipt, so a hook pays one fsync instead of three to six.
- Process start sets a floor of 3 to 10 ms on every path. A 100x factor on a
  path that takes 40 ms would need the hook to answer in 0.4 ms, below that
  floor.
