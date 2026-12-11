# Confirming an unchanged workspace and session

The baseline is b65d3f87. The experimental implementation is 315f6a7a. Two unchanged, successful core decisions with no events can share one SQLite FULL transaction. A positive response is sent only after both original command/outcome receipts commit. On a change, retry, conflicting ID, error, or an older coordinator, the client sends the ordinary requests with their original IDs. This covers a pair of registrations. A hook still has other requests and transactions.

The candidate costs 186 additional owned production lines under the frozen census, bringing production to 137,588. The same census reports 190,709 verification lines and no change to Cargo.lock. The milestone starts at 137,402 production lines. The 100× and 50% targets remain open.

| Warm prompts | Baseline median | Candidate median | Baseline / candidate timeouts |
| --- | ---: | ---: | ---: |
| Baseline first, 50 pairs | 448.61 ms | 354.91 ms | 2 / 3 |
| Candidate first, 50 pairs | 451.09 ms | 291.28 ms | 3 / 1 |
| All 100 pairs | 451.09 ms | 305.55 ms | 5 / 4 |
| Successful attempts only | 435.16 ms | 294.56 ms | 95 / 96 successes |

The observed difference of the all-attempt medians is 145.54 ms or 1.48×. Every measured process exited zero, including the nine timeouts. The per-attempt diagnostic distinguishes these failures. All 200 measurements retained 20 peer grants. Independent five-run Hyperfine medians reversed direction across blocks (199/289 ms and 712/458 ms for baseline/candidate). There is no portable speedup or p99 claim.

Of 91 pairs where both attempts succeeded, 87 returned byte-identical stdout. Each arm in each block delivered the same 777-byte briefing once, on a different iteration. The per-arm runs have independent clocks, Git observation and grant renewals. Those runs alone cannot establish identical delivery timing.

A separate four-cell experiment ran both client versions on both server versions, using synthetic inputs with prompt IDs 1, 2, 2 and 3, two peers, a 24-file tree and three edits. All four cells returned identical stdout, stderr, exit codes and the same registration, presence, prompt, context, briefing and delivery-confirmation receipt counts after each step. The real-daemon regression in tests/daemon.rs at 315f6a7a aborts the second receipt insert, checks that neither receipt survived, checks the fallback on a new session, kills and restarts the daemon after a successful pair, replays both receipts independently and checks that changed content under the same ID is refused. The test passed.

Initial single restarts invalidated all 20 grants in both arms. The two baseline first prompts took 485 and 689 ms. The candidate took 605 ms in one block and timed out at 1,509 ms in the other. These restart samples are separate from the warm measurement.

Run benchmarks/hot-path/prompt_pairs.py, restored from commit 06106ce2, as in profile.md. The binary digests for this run were c91f16b80cfc47b94fb86fa536dfdb404d42860c7be94290462bb707a7116ac9 and 0d7d2924dae16ab70ac86828cb64b0a7dd08271c1d4a9ba572d8039e5e5ee57c. The measured prototype differs from its recorded source commit only in the visibility of the crate-private type's validation method. Both releases used the same compiler flags.

```sh
cargo test --release --locked --test daemon confirming_registrations_preserves_durable_individual_receipts
```

A follow-up restarted each disposable coordinator 20 times, alternating restart order within pairs. All 40 restarts had zero surviving peer grants. Baseline timed out on 13 of its 20 first prompts, with median latency 1,505.63 ms. The prototype timed out on 16, with median latency 1,506.06 ms. Median time until status succeeded was 802 ms for baseline and 2,821 ms for the prototype. These observations do not isolate a cause. They do prevent claiming a first-prompt improvement.

Six release-mode integration binaries passed 35 tests when run serially, including crash-after-ack, framing, hook deadlines, liveness and the rollback/replay check. An earlier two-thread run failed the socket-readiness test before a request was sent. The failure and the serial result are both retained. The prototype stays on its review branch while first-prompt timeouts remain unresolved.

A separate cold control seeded one database from the 20,000-file fixture after a successful prompt and 20 checked grants. Each of 32 restarts received a fresh byte-identical store, the same Git checkout and empty derived indexes. The seed SHA-256 was d70bed24a1d996d2498d9ff273a2f20203dbf836b1ceb320763d7be078cdd67f. Each of four client/server combinations occupied each test position twice. All coordinators exited cleanly and all old grants were invalidated.

| Server | Client | First prompt median | Daemon-ready median | Timeouts / 8 |
| --- | --- | ---: | ---: | ---: |
| Baseline | Baseline | 546.66 ms | 262.88 ms | 1 |
| Baseline | Prototype | 170.79 ms | 365.22 ms | 0 |
| Prototype | Baseline | 487.63 ms | 428.59 ms | 1 |
| Prototype | Prototype | 674.65 ms | 534.27 ms | 1 |

Daemon-ready is the daemon's own readiness message, observed before the status probe and first prompt. Eight observations per cell on a busy host do not resolve the cause of the differences. The combined candidate still has no demonstrated first-prompt improvement.

## Trunk comparison on 2026-12-02

The baseline was 20fe7a24. Candidate 081c68c4 ports the registration pair and preserves both outcomes across a restart. A storage error stops the hook. An older coordinator's explicit refusal allows the two individual requests.

One run alternated 40 samples per build on each of seven paths. Each arm used its own real coordinator and Git checkout with 20,000 files, 300 dirty files and 20 active peer grants. All 560 timed processes succeeded and the harness recorded zero timeouts. It supplied synthetic Claude Code hook input. At 40 samples the reported p99 is the largest observed value. The [sample rows](data/registration-pair-2026-12-02.jsonl) preserve every observation, and the [harness report](data/registration-pair-2026-12-02.json) records each summary.

| Path | Baseline p50 / p99 (ms) | Candidate p50 / p99 (ms) | Baseline / candidate at p50 | At p99 |
| --- | ---: | ---: | ---: | ---: |
| process_floor | 2.84 / 3.85 | 2.85 / 4.98 | 0.996× | 0.773× |
| prompt | 21.02 / 27.25 | 21.03 / 29.39 | 1.000× | 0.927× |
| read | 14.86 / 22.92 | 15.07 / 18.69 | 0.986× | 1.226× |
| write_check | 32.65 / 52.32 | 32.41 / 49.72 | 1.007× | 1.052× |
| write_done | 26.94 / 37.14 | 27.76 / 40.59 | 0.970× | 0.915× |
| status | 3.63 / 5.13 | 3.78 / 4.80 | 0.960× | 1.069× |
| status_mine | 57.31 / 78.45 | 59.34 / 87.99 | 0.966× | 0.892× |

The host ran macOS 27.2 on an Apple M6 (arm64). One-, five- and fifteen-minute load averages were 8.98, 6.11 and 4.40 at the start and 7.90, 6.19 and 4.50 at the end. Other builds were active. Both binaries used the locked release profile with Rust 1.100.0. Both builds reported that the toolchain could not strip debug information. SHA-256 digests were `47e8b55666d5c388cd2f7f4e583ebc8b05176bd84c0855a3208162c71f0c8260` (baseline) and `165d387cee9f556eb95d10767d98f20611fa6658ce0e930870f103c1b3a7f407` (candidate).

To reproduce both arms from this repository, apply the [candidate patch](data/registration-pair-2026-12-02.patch) to the measured baseline in a separate checkout. The patch uses a neutral mail header and omits the local attribution trailer. Applying it there produces source tree `9d83b12b8a296d4011a60cfafa04e784e18b543b`.

```sh
git worktree add --detach /tmp/ls963-pair 20fe7a248c5ef69700966882757c38efd476f388
cargo build --locked --release --bin langspan --manifest-path /tmp/ls963-pair/Cargo.toml --target-dir /tmp/ls963-build
cp /tmp/ls963-build/release/langspan /tmp/ls-963-before
git -C /tmp/ls963-pair am "$PWD/docs/evidence/hot-path/data/registration-pair-2026-12-02.patch"
git -C /tmp/ls963-pair rev-parse 'HEAD^{tree}'
cargo build --locked --release --bin langspan --manifest-path /tmp/ls963-pair/Cargo.toml --target-dir /tmp/ls963-build
cp /tmp/ls963-build/release/langspan /tmp/ls-963-after
mkdir -p /private/tmp/b963
python3 -I -B benchmarks/hot-path/bench.py --langspan /tmp/ls-963-before \
  --langspan /tmp/ls-963-after --samples 40 --base /private/tmp/b963 --rows
```

A separate synthetic Codex pre-write on a real SQLite file counted the committed WAL frames for each request. The first registration of the workspace and session took the ordinary path. Warm registrations went from two commits per pair to one. The full warm hook still committed its admission and its liveness report. The baseline and candidate each returned an admission in every client/coordinator version combination. Background work can commit between requests, so the regression test locates both receipt IDs in the same committed transaction.

The prompt median differed by 0.01 ms. This experiment supplies no general latency improvement and leaves the whole-hook criterion open. In particular, the message and signature delivery tests require a durable offer while stdout is blocked and a later confirmation after a successful write. A failed write must leave delivery pending. Issue #964 calls for another comparison after a whole-hook change lands.

[ADR 0001](../../adr/0001-local-coordination.md) requires a durable receipt before a mutation is published or acknowledged. [ADR 0008](../../adr/0008-derived-source-index.md) requires the coordinator to save a signature offer with its briefing receipt and to confirm only after the hook writes the complete reply. For messages, `overlapping_prompts_place_a_pending_message_in_one_reply` in [the output tests](../../../tests/messages/output.rs) fills the stdout pipe, reads the committed offer from another database connection, then drains stdout and verifies delivery. One commit before stdout cannot confirm whether that write succeeded. One commit after stdout leaves the offer unpublished while the pipe is blocked. A connection dropping during either phase cannot identify which bytes the host received.

The owner can retain both delivery guarantees and define the target per phase. Under that contract, an output-bearing hook could commit its offer before stdout and its confirmation afterward. Fresh request IDs would still require durable receipts, and retries that change nothing would require no receipt write. Issue #963 would need revised acceptance criteria and a whole-phase implementation. Its current one-commit-per-hook acceptance criteria and the dependent #964 measurement remain open.
