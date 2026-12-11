# Where the prompt waits

The behavior and denominator were frozen in contract.md. Measurements on the pinned trunk b65d3f87 used the release profile with line tables, three build jobs, and incremental compilation off. The host was an Apple M6 Mac mini running macOS 27.2 with Rust 1.100.0. Each timed operation spawned the real CLI, processed one UserPromptSubmit and exited. The daemon and Git checkout persisted between prompts. No agent or model ran during the operation. Other agents and builds were using the machine.

The synthetic checkout had 20,000 tracked files, 300 dirty files and 20 peer sessions holding distinct files. The clean Git tree was 570022280cfafa283cb7b264bc212a67b9dbf409. Seeding the peers through unchecked tool hooks had produced 19 active holders on an earlier run. That run was excluded. The harness now registers the peers and requests their grants with the shipping CLI. It checks the active set, paths and receipt identities outside the timer. Starting the CLI with --version alone took a median 2.06 ms in 30 processes on this host.

| Separate measurement | Sample and result |
| --- | --- |
| Hyperfine 2.0.0, process start to exit | 20 timed prompts after two warmups, all-attempt median 500.06 ms. The 17 successful replies had a median of 485.18 ms. Three attempts timed out. |
| Samply 0.13.1, full local process tree | 20 prompts, one timeout. Median hook process lifetime 395.67 ms. Median Git child lifetime for resolving the target branch 20.51 ms. |
| Release diagnostic build with phase clocks | 20 prompts, four timeouts, 17,140.9 ms aggregate elapsed. Within these windows the serialized writer spent 10,781.6 ms in 120 SQLite commits and 2.1 ms cloning state. Background activity can contribute. |

Removing every observed commit interval, with all remaining work held constant, gives an optimistic 2.70× for that diagnostic trace. This is a bound for that intervention, not for every possible design. The checkouts had normal filesystem caches. The trace does not isolate every scheduler or disk wait. The three samples above use separate runs and their times must not be subtracted from one another. The diagnostic and production binaries have different hashes.

For a candidate, build both revisions with identical flags into separate target directories. The paired driver was removed later; restore it with `git show 06106ce2:benchmarks/hot-path/prompt_pairs.py`. Run it from the tree containing it. It alternates both binaries in each block and reverses the order in the second block. It writes every stdout, stderr, elapsed time, coverage, timeouts and grant check. It also exports Hyperfine measurements per block and records the first prompt after a restart, when old grants are invalidated. Use a fresh output directory. The base path must be short enough for a Unix socket.

```sh
CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  cargo build --release --locked --bin langspan
python3 -I -B benchmarks/hot-path/prompt_pairs.py --baseline "$BASELINE_BIN" \
  --candidate "$CANDIDATE_BIN" --base "$PRIVATE_BASE" --output "$EVIDENCE/pairs"
```
