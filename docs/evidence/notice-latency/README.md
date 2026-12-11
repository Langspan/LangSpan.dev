# Interface notice latency to a dependent's admission (issue #896)

[#881](https://github.com/Langspan/LangSpan.dev/issues/881) sets a target of
a p99 under 50 ms. The clock starts when one session's interface change is
sent to the coordinator. It stops when another session's write to a listed
dependent comes back held, the hold that tells that session of the change.
This file records that latency.

## Method

[`tests/hot_path_bench/notice.rs`](../../../tests/hot_path_bench/notice.rs)
starts a real coordinator with a workspace and two sessions, then sends three
requests per sample over its Unix socket, each on a connection of its own:

- `observe`: `observe_interface`, a changed signature in `src/api.rs` that
  lists `src/main.rs`.
- `admit`: the other session's `admit_tool` write to `src/main.rs`. The run
  fails unless it comes back `interface_held`.
- `status`: a read-only request. It crosses the same socket and coordinator
  but commits nothing, so it is the control for the store's commit.

`notice_to_hold` is `observe` plus `admit`. No process starts inside a sample,
so a hook's own process start (about 6 ms at the median, in
[the hot-path baseline](../hot-path/README.md)) is not included. Each file
`*-rows.jsonl` keeps one row per sample.

```sh
LANGSPAN_NOTICE_LATENCY_BENCH='--langspan target/release/langspan --samples 1000 --rows' \
  cargo nextest run --test hot_path_bench --run-ignored only --no-capture notice_latency_at_full_size
```

The runs below used the same benchmark as a Python script,
`benchmarks/hot-path/notice_latency.py`, until December 2026.

## Hardware and version

Apple M6, 12 cores, 16 GB, macOS 27.2. LangSpan 0.23.0, a release build of
trunk `c17db340`, binary SHA-256 `fe542801…`. 30 November 2026, 1,000 samples
per run, three runs back to back with the load average between 4 and 6. About
ten agent sessions were building and testing this repository on the USB disk
at the time.

## Results

The coordinator's state directory sat on a different disk in each run. A
user's state directory is on the boot disk by default.

| State directory on | `notice_to_hold` p50 ms | p99 ms | max ms | `status` p99 ms | Samples at 50 ms or more |
| --- | ---: | ---: | ---: | ---: | ---: |
| Boot disk, internal SSD ([boot-disk.json](boot-disk.json)) | 0.38 | 1.14 | 29.1 | 0.34 | 0 of 1,000 |
| RAM disk ([ram-disk.json](ram-disk.json)) | 0.36 | 0.89 | 1.55 | 0.24 | 0 of 1,000 |
| USB SSD shared with the builds ([usb-disk.json](usb-disk.json)) | 0.94 | 197.68 | 818.62 | 0.35 | 38 of 1,000 |

- **On the boot disk the target is met:** p99 is 1.14 ms against 50 ms.
- **On the busy USB disk it is not:** p99 is 197.68 ms.

## The slow step

The slow step is the store's durable commit. Both `observe` and `admit` record
an event and commit it with `synchronous=FULL` before replying. On the USB
disk each of these two writes had a p99 near 100 ms, while `status`, which
commits nothing, stayed at 0.35 ms on the same socket and coordinator. On a RAM
disk the same writes had a p99 of about 0.5 ms. The slow samples come in runs
of consecutive samples, while other processes flush to the same disk.

Earlier runs on the same USB disk, with the same three requests, varied with
the builds around them: one had a `notice_to_hold` p99 of 445.7 ms, another
2,310.95 ms. Those runs used an uncommitted copy of the script, so they are
not retained.

**Follow-up:** [#788](https://github.com/Langspan/LangSpan.dev/issues/788)
already covers this cost. It asks for at most one durable commit per hook run.
The [hot-path evidence](../hot-path/README.md) measured the same fsync, 40 to
82 ms on average under disk load. A hold costs two commits: the change's and
the refusal's record that the session was told. Neither can be skipped
without losing the record that makes the hold happen once. On a disk that
stalls flushes, the tail is set by the disk.

## What this does not show

- One machine, and one dependent with one notice in the coordinator. A
  coordinator holding many sessions and notices was not measured.
- The time from a file being saved to the indexer sending `observe_interface`
  is not included. Here the change is sent directly.
- It shows how fast the hold can be returned, not that an agent reads it. The
  [real-host rerun (#897)](https://github.com/Langspan/LangSpan.dev/issues/897)
  measures that.
