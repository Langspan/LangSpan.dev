---
name: performance-engineering
description: Make LangSpan measurably faster or cheaper without changing what it does. Use when asked to speed something up, cut latency, CPU, memory, I/O or cost, find a bottleneck, or reach an ambitious target such as "make this 100× faster", including for hooks, the coordinator, SQLite, the CLI, tests or CI.
---

# Performance engineering

Before the first edit, run the workload on the original tree and keep the
measurement. After the last edit, run the same workload and the behavior
checks on the final tree. Record which tree produced each result.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-001 Ambitious
objectives, EXE-002 Hill climbing, EXE-003 Empirical verification, EXE-006
Architectural leverage, EXE-007 Constraint preservation, EXE-004 Research
persistence, EXE-011 First-principles investigation, VER-002 Independent
test oracle, VER-009 Continuous regression detection, REV-005
Evidence-bound verification and UX-004 Perceived latency. For token cost,
add PAR-015 Cache-stable context. For a concurrent
path add SYS-001 to SYS-003; for the terminal interface add DES-014. If the
change also restructures code, load `behavioral-equivalence`.

## Protect first

- Name the user-visible path and its hard constraints: admission decisions,
  wire formats, durability and every refusal.
- Freeze the oracle before editing. The existing tests, `tests/protocol.rs`
  vectors and the golden files stay unchanged; see `test-integrity`.
- Record the baseline revision, workload, sample count, hardware and units.
  The denominator never changes after this point.

## Method

1. **State the target and units:** p50, p95 and p99 latency, throughput,
   wall-clock time including waits, CPU, memory or cost. If the target is a
   stretch goal, write down the assumed limit it challenges.
2. **Measure the baseline** with the benchmark for that path, such as
   `python3 -I -B benchmarks/hot-path/bench.py --langspan BASE_BIN --langspan
   CANDIDATE_BIN --base SCRATCH_DIR` for hook admission, which interleaves the
   builds it is given. Keep raw
   rows, failed runs and timeouts, not only a summary.
3. **Profile the whole path** before touching code: CPU, allocation,
   subprocesses, file and socket I/O, SQLite query plans (`EXPLAIN QUERY
   PLAN`), lock waits, queueing and serial waits. Find where the time goes.
4. **Challenge the architecture.** Look for work that need not happen: a
   round trip, a repeated parse, polling, a serialized step. Removing a
   category of work is how a 100× gain happens; tuning a function rarely is.
5. **Write competing hypotheses**, each with the measurement that would
   refute it.
6. **Hill-climb.** Make one isolated change, rerun the same workload, run the
   behavior checks, then keep it or revert it. Record every trial with
   `python3 -I -B scripts/experiment-ledger.py add --file target/ledger.jsonl`
   with its hypothesis, revision, command, metrics and verdict, kept and
   rejected alike.
7. **Escape a plateau** with a larger design change: batching, an index,
   incremental computation, or parallel independent work where safety
   allows.
8. **Verify the final candidate** with repeated samples, under load and
   adverse conditions, and report the variance.
9. **Ask an independent reviewer** to challenge the benchmark, the workload
   and the oracle before you report.

## Before reporting a number

Answer each question with evidence, or the number isn't ready:

1. What limits this path now, and does the number agree with that limit?
2. Were both sides built the same way, such as release builds on both?
3. Is the result physically plausible for the work done?
4. Did every run do the work, with errors and work counts checked?
5. Does it reproduce: at least five interleaved runs per side, reported as
   median and range?
6. Does it matter end to end, and what share of the whole path is it?
7. For agent cost: were the host version, model, effort and tool settings
   the same in both arms, and is the cost divided by accepted results,
   failed attempts included? The same model scored and cost differently in
   three harnesses, and more effort passed fewer checkpoints at
   four times the cost.

## Tools

For a storage change, trace the transaction owner and the cost of the read with the [SQLite store example](references/sqlite-store.md).

- For token cost, the [prompt-cache rules](references/prompt-cache.md): `/usage`, `codex exec --json` and separate cache-read and cache-write counts. Tool descriptions, returned results and instructions are separate costs; a clock or ID early in the prompt makes everything after it a full-price read.
- `benchmarks/hot-path/bench.py` and the other benchmarks in `benchmarks/`.
- `cargo nextest run --workspace --locked`, whose timings show slow tests.
- A platform profiler (`perf`, Instruments, `cargo flamegraph`) if it is
  installed; check before relying on one.
- `scripts/experiment-ledger.py` for the experiment record.

## Examples

- Good: admission takes 4 ms. The profile shows 3 ms in reconnecting to the
  coordinator. Keeping one connection removes the reconnect. The same 10,000
  requests now take 1 ms at p99, and every admission test still passes.
- Bad: memoizing one function, measuring a different workload afterwards
  and reporting "40% faster".
- Bad: skipping the `fsync` that durability depends on.
- Bad: trimming tool output to save tokens and reporting the saving, while
  the bill rose from extra calls.

## Evidence and acceptance

- The baseline and candidate revisions, workload, sample count, hardware,
  distributions and the ledger of trials.
- The behavior checks run on both revisions, with counts.
- A reviewer can rerun the benchmark command and reproduce the numbers
  within the reported variance.

## Continue, stop or escalate

- Continue with a fundamentally different approach when one fails, within
  the authorized time and cost.
- Stop when the target is met, or report the measured limit and what blocks
  further gains.
- Escalate before changing durability, a wire format or a security control,
  or before adding a dependency.

## Failure modes

- Optimizing before profiling.
- Comparing different workloads or machines.
- Dropping slow or failed runs from the data.
- Keeping changes that didn't measurably help.
- Calling a faster spinner a faster system.
