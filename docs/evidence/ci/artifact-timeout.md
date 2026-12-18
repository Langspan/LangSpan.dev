# Linux test archive download timeouts on 18 December 2026

Linux shard 2 reached the blob download on two different hosted runners and exhausted two consecutive 480-second download steps on each. Ten sibling Linux jobs consumed the same respective artifacts successfully. The logs locate the failure between blob transfer start and completion of download and extraction. They contain no byte-progress or extraction timings to distinguish a slow connection, a stopped stream, or a local extraction stall.

## Bytes per shard

The second Linux build archived **295 binaries** (294 test binaries and one non-test binary), 14 linked paths and one standard library. Nextest wrote 369 files into `tests.tar.zst` in 69.41 seconds. macOS archived the same counts in 21.59 seconds. Each artifact also contains the matching `cargo-nextest`. The workflow stores both files with ZIP compression level zero because the workspace archive already uses long-distance Zstandard compression. [Linux build](https://github.com/Langspan/LangSpan.dev/actions/runs/50302851768/job/155161072168) · [macOS build](https://github.com/Langspan/LangSpan.dev/actions/runs/50302851768/job/155161072144)

| Run (attempt 1) | Linux bytes per download | macOS bytes per download |
| --- | ---: | ---: |
| 50297715209 | 2,458,879,893 | 1,043,170,435 |
| 50302851768 | 2,459,194,291 | 1,043,393,723 |

One successful six-shard Linux pass requests 14.76 GB at the second run's size. A shard downloads and extracts the whole archive, lists every test, computes its time-based assignment, then checks its selected count before running. A per-shard artifact would require moving assignment to the build and packaging the binaries for each filter, including shared runtime dependencies and metadata. A binary containing tests assigned to several shards would travel in each relevant artifact. [Shard consumer](../../../scripts/test-foreign-home.sh)

## Concurrent downloads

| Run | First Linux download (UTC) | Shard 2 start | Successful Linux siblings | First macOS download |
| --- | --- | --- | --- | --- |
| 50297715209 | 12:51:01, shard 4 | 12:51:06, tied with shard 1 | 22–129 s | 12:58:08 |
| 50302851768 | 13:22:19, shard 4 | 13:22:24, last | 24–97 s | 13:25:02 |

All six Linux downloads overlapped initially in each incident. By the first macOS download, all five healthy Linux downloads had finished. The two platforms pulled separate blobs. In the second job even the last macOS download finished before shard 2's retry began. Concurrent reads could increase load, but these incidents also include a timeout with no sibling downloads in progress. Shard assignment runs later than the failure. [First shard 2 log](https://github.com/Langspan/LangSpan.dev/actions/runs/50297715209/job/155147625493) · [Second shard 2 log](https://github.com/Langspan/LangSpan.dev/actions/runs/50302851768/job/155165106222)

The Linux aggregate in the second run downloaded and verified all five available JUnit artifacts in about a second. `digest-mismatch: error` was the action's configured policy. Shard 2 never ran tests or produced JUnit, and the aggregate gate failed. [Aggregate log](https://github.com/Langspan/LangSpan.dev/actions/runs/50302851768/job/155174521796)

## Download time in 20 green runs

The 20 most recent successful `check.yml` merge-group runs before the incidents all completed on attempt 1. The jobs API returned six successful Linux download steps per run. Each cell is the step's `completed_at - started_at` in seconds, including the action's extraction. Across 120 observations the median was **73 s**, nearest-rank p95 **244 s**, and range **19–363 s**. Shard 2 alone had median **109 s**, p95 **256 s**, and range **22–363 s**. The 480-second limit was 1.97 times the pooled p95. Successful runs characterize normal completion and cannot measure how much longer a timed-out transfer needed.

| Run | Linux 1 | 2 | 3 | 4 | 5 | 6 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 50225339071 | 77 | 58 | 140 | 36 | 19 | 23 |
| 50194575000 | 26 | 76 | 85 | 88 | 112 | 57 |
| 50187236992 | 106 | 122 | 152 | 80 | 55 | 135 |
| 50186707179 | 93 | 22 | 53 | 113 | 22 | 24 |
| 50158261056 | 155 | 30 | 75 | 21 | 160 | 22 |
| 50155923857 | 167 | 183 | 187 | 278 | 209 | 208 |
| 50155761154 | 52 | 363 | 21 | 178 | 208 | 21 |
| 50086180874 | 105 | 256 | 255 | 293 | 240 | 249 |
| 50072239988 | 24 | 134 | 157 | 86 | 128 | 138 |
| 50064672819 | 239 | 162 | 24 | 23 | 191 | 26 |
| 50062456520 | 26 | 114 | 74 | 29 | 29 | 45 |
| 50060817679 | 155 | 27 | 48 | 122 | 77 | 26 |
| 50048706619 | 50 | 47 | 22 | 24 | 23 | 24 |
| 50048592456 | 24 | 120 | 81 | 244 | 112 | 118 |
| 50044374538 | 123 | 58 | 62 | 35 | 31 | 56 |
| 50043230327 | 81 | 136 | 57 | 43 | 35 | 58 |
| 50040661135 | 35 | 45 | 84 | 24 | 30 | 64 |
| 50040241517 | 42 | 43 | 80 | 72 | 29 | 21 |
| 50040140347 | 48 | 108 | 31 | 86 | 39 | 34 |
| 50039093519 | 75 | 110 | 38 | 207 | 117 | 54 |

Reproduce a row with the authenticated GitHub CLI and a run ID from the table.

```sh
gh api "repos/Langspan/LangSpan.dev/actions/runs/$run/attempts/1/jobs?per_page=100" \
  --jq '.jobs | sort_by(.name)[] | select(.name | test("^Linux tests [1-6]$"))
    | .name as $job | .steps[] | select((.name | contains("download-artifact"))
    and .conclusion == "success") | [$job, .started_at, .completed_at] | @tsv'
```

For the two failing runs, include every executed download step when replaying this query. The first timeout appears as success in the jobs API because the workflow uses `continue-on-error`. The job logs record both timeouts.

## Smallest proposed change

Trial a higher Zstandard level on the Linux archive producer while keeping long-distance matching. This changes one compression setting and preserves every test binary, line table, digest check and shard assignment. The measured exposure is 2.46 GB per runner. The underlying transfer failure remains unresolved, so smaller transfers are a mitigation to test. Extending the timeout has little support in the green sample.

For the coordinator's trial, compare the existing and candidate encodings of the same tar stream, verify identical decompressed hashes, then measure archive creation, bytes, download step durations and time to the Linux aggregate on hosted runners. Keep the change only if fewer bytes translate into faster completion after including producer time, with the same six JUnit reports and test counts. If stalls recur, capture bytes received and extraction progress on the affected runner before changing shard concurrency.
