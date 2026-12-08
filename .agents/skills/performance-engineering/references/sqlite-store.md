# Diagnose a store change

Determine which bytes are authoritative. Event history, receipts and retention snapshots in the coordinator store support restart and retries. The graph index is derived and rebuildable. A rebuild strategy for the latter can destroy evidence if applied to the former. Use a disposable database or consistent backup. A copy of the main SQLite file alone can omit committed WAL frames. [WAL documentation](https://sqlite.org/wal.html)

1. Trace the write through `Store::commit_with_snapshot`. To change batching, follow each failure return, retained retry ID and replay boundary. The hook batching change was reverted in [#1076](https://github.com/Langspan/LangSpan.dev/pull/1076).
2. For a slow read, populate a representative history with skew and measure a selective request as well as the worst supported page. Inspect `EXPLAIN QUERY PLAN` against the bundled SQLite version. Record whether it seeks by the filter and ordering keys, the presence of a temporary sort, end-to-end latency and added write cost. SQLite may change the textual plan between releases. [Query-plan guide](https://sqlite.org/eqp.html)
3. For contention, time statement execution separately from acquiring the write transaction. Keep one reader open while the writer commits, then release it and observe checkpoint progress, WAL size and bounded busy handling. WAL still has one writer.
4. Exercise migration from a real older store in scratch. Reopen after an interrupted transaction and replay again after retention. Compare state, retry outcome and surviving history. The v4 migration assigned one recording time to existing events. That timestamp cannot order individual historical actions. [Store and migration](../../../../src/store.rs)

Run `cargo test --locked --test store_invariants --test golden_stores` and retain executed counts.
