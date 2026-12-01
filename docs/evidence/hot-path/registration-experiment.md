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

Run benchmarks/hot-path/prompt_pairs.py as in profile.md. The binary digests for this run were c91f16b80cfc47b94fb86fa536dfdb404d42860c7be94290462bb707a7116ac9 and 0d7d2924dae16ab70ac86828cb64b0a7dd08271c1d4a9ba572d8039e5e5ee57c. The measured prototype differs from its recorded source commit only in the visibility of the crate-private type's validation method. Both releases used the same compiler flags.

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
