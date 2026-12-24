# Stale agent recovery

Two callers race to adopt one session's uncommitted lines. The source stops answering, can exit without an end report, and can resume under a verified new process identity. Silence alone gives neither caller a claim. Once the coordinator records the exit, the first live caller can adopt. Its retry keeps that claim. If Bob ends, his next adoption request returns `session_ended`, even if the source is still running. [Adoption issue #161](https://github.com/Langspan/LangSpan.dev/issues/161) and [swarm epic #1142](https://github.com/Langspan/LangSpan.dev/issues/1142).

## Rust transitions at `f8894b55`, with Sweep and Resume updated for [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)

| Model action | Implementation |
| --- | --- |
| Sweep | `src/daemon/liveness_worker.rs::record_batch` records a periodic probe unless newer evidence arrived while it ran. `crates/langspan-core/src/sessions.rs::finished` accepts an observed exit as evidence the source ended. |
| EndBob, Adopt | `crates/langspan-core/src/sessions.rs::decide_session_end` ends a caller. `crates/langspan-core/src/sessions.rs::adopt` decides its claim and `crates/langspan-core/src/sessions.rs::apply_session_adopted` records the transfer. The model keeps the set of all callers credited for this parcel so a later grant cannot hide an earlier one. |
| Resume, Expire, ReplayOldGrant | `src/daemon/liveness_worker.rs::probe_command` verifies the old process exited and the new one is alive. `crates/langspan-core/src/sessions/process.rs::apply` invalidates active leases on resume. `crates/langspan-core/src/lib.rs::expiry_events` ends a lease at its deadline. `src/store.rs::lease_valid` checks the recorded lease when the old admission reply is replayed. |

## Bounds and results

One workspace, one coordinator generation, one original grant, one exit, at most one resume and two known adopters. Carol stays live. A continuously enabled sweep eventually runs and identifies the exited process. If the source resumes before the sweep, the resumed source can retain its work. R4 checks availability to a live caller while the source stays ended, without requiring anyone to choose adoption. Claims concern the coordinator's decision. Journal rewrites, subagent lines, chained adoptions and writes after resume are outside the model.

Run from this directory with the [HookReceipts tools version](../../hot-path/model/README.md), TLC2 2.19. Set `TLA2TOOLS` to the jar's absolute path. The commands use GNU `timeout` and a fresh state directory per run.

```sh
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Checked.cfg StaleAgentRecovery.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Witness.cfg StaleAgentRecovery.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config EndedCaller.cfg StaleAgentRecovery.tla
```

| Configuration | TLC2 2.19 on macOS arm64, one worker |
| --- | --- |
| Checked | 739 states generated, 180 distinct, depth 10. All four properties held in under 1 second. |
| Witness | Removing the prior-claim guard violates R1 in five actions (exit 12, under 1 second). Stop answering, exit, sweep, grant Bob the lines, grant Carol the same lines. |
| EndedCaller | With all guards enabled, TLC reaches the requested recovery scenario in eight actions (exit 12, under 1 second). Carol adopts after the sweep. The source resumes and replays its lost lease. Bob's adoption request returns `session_ended`. Only the assertion that this state is unreachable fails. |

The real core refuses the second caller with `already_adopted` and permits the first caller's retry. The same suite checks adoption after an observed exit and the ended caller's refusal without changing state. The process tests check that probing preserves lease authority and resuming invalidates the old grant. [Adoption regressions](../../../../crates/langspan-core/tests/core/adoption.rs), [liveness regressions](../../../../crates/langspan-core/tests/core/liveness.rs), and [invariants R1–R4](../../../invariants.md).
