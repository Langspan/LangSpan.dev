---
name: invariants-and-concurrency
description: Find, state and check LangSpan's invariants for safety, progress and consistency, and reason about concurrent behavior. Use when asked to find implicit invariants, prove or disprove a property, investigate a race, deadlock, starvation, stall or agents stuck waiting, or change how leases, admission, the landing queue or message delivery order and wait. Not for a routine edit that leaves concurrency unchanged.
---

# Invariants and concurrency

State what must never happen and what must eventually happen, then try to
break both. A finite run is evidence within its bounds, not a proof.

## Load

From the [catalog](../../../docs/engineering/catalog.md): SYS-001 Liveness,
SYS-002 Deadlock freedom, SYS-003 Linearizability, UX-001 Coyote time, UX-006
Graceful degradation, EXE-009 Invariant discovery, EXE-010 Constructive research assumptions,
EXE-004 Research persistence, VER-001 Vacuous truth,
VER-005 to VER-008, REV-007 Independent verification, ORG-005 Timers as a
symptom and ORG-012 Formal models for key flows. Read the
distinctions under [the engineering and product principles](../../../docs/engineering-standard.md#engineering-and-product-principles)
and the constraints in `AGENTS.md`.

## Protect first

## Method

1. **Inventory** the actors, shared resources, owners, operations,
   transitions, clocks, deadlines and trust boundaries of the path.
2. **Write each property** as a precondition, postcondition or invariant.
   Label it safety, liveness, starvation freedom or consistency, and state
   its assumptions.
3. **Name the authoritative point** where each operation takes effect, and
   which reads may be stale.
4. **Model adversarial histories:** competing requests, retries, duplicate
   or reordered delivery, a lost acknowledgment, a stale source, an expired
   lease, a coordinator crash, an interrupted gate, a moving branch and an
   unavailable remote.
5. **Check acquisition order and bounded waits.** Every wait has a bound and a
   recovery. Draw the wait-for graph for a suspected deadlock.
6. **Test the properties** with property generation, fault injection and,
   where it fits, bounded model checking. Use real processes, sockets and
   SQLite, as `tests/land/line_writer.rs`, `tests/hosts/spool.rs` and
   `tests/coordinator/messages/output.rs` do.
7. **Keep counterexamples** minimized, as regression tests.
   - Stop the worker after the effect and before its receipt is saved, then
     retry with the same request ID and arguments. Count the durable effects
     and recheck any authority that can expire.
   - Let a claim lapse, let another holder take the task, then deliver the
     first holder's result.
   - Show a trace that reaches the intended success, so a safety property
     can't pass on a model where nothing happens. Remove each guard in turn
     and keep the counterexample it lets through.
8. **Report the scope:** what is proved, what is checked to which bounds, and
   what is open.

## Tools

- `proptest`, already a dependency, as in
  `crates/langspan-core/tests/core/properties.rs`.
- Real processes, sockets and SQLite in tests, as `tests/land/line_writer.rs` uses them.
- A bounded model checker such as Loom or TLA+ only after checking its fit
  and adding it through [dependencies and supply chain](../../../docs/engineering.md#dependencies-and-supply-chain).

## Examples

- Good: two landings queue. The test releases the first holder, shows the
  second gets its turn, then repeats with the holder killed to show expiry
  recovers.

## Evidence and acceptance

- The written properties, their assumptions and their bounds.
- The schedules exercised, with counts, and every counterexample kept.
- Recovery and eventual progress shown under the stated assumptions.

## Continue, stop or escalate

- Continue with a different technique when one finds nothing: a model, a
  new generator or a different fault.
- Escalate a property whose fix changes a protocol, a lease rule or an ADR.

## Failure modes

- Confusing safety with progress.
- Treating a stale snapshot as authoritative.
- Sleeping in a test instead of waiting for an observed event.
