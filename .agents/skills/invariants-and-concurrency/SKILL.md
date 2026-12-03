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
VER-005 to VER-008 and REV-007 Independent verification. Read the
distinctions under [the engineering and product principles](../../../docs/engineering-standard.md#engineering-and-product-principles),
and the constraints in `AGENTS.md`: liveness never extends a lease, and
admission is cooperative.

## Protect first

- Never extend authority through timing grace or liveness. An expired lease
  stays expired.
- Keep `decide` and `apply` as the only entry points and the store's single
  write path.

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
   SQLite, as `tests/landing.rs`, `tests/spool.rs` and
   `tests/messages/output.rs` do.
7. **Keep counterexamples** minimized, as regression tests.
8. **Report the scope:** what is proved, what is checked to which bounds, and
   what is open.

### Worked bounded check

The [interface-hold model](../../../crates/langspan-core/tests/interface_hold_model.rs)
asks whether an uninformed session can write a file that depends on a changed
symbol. Run `cargo test --locked -p langspan-core --test interface_hold_model`.
Record the revision, depth, number of sessions, files and worktrees, and the
test count. The checker replays real core decisions against a separate event
ledger. Preserve a shortest failing action trace. An exhaustive pass within
that model leaves longer histories, unmodeled transitions and scheduler
fairness open. A progress proof would also need an explicit assumption that
an eligible waiter is eventually scheduled. For a smaller symbolic claim,
the [Kani waiter example](../../../docs/evidence/hot-path/kani/README.md)
pins the extracted predicate, fixed generation and deadlines, and the
unwinding bound. Its result applies to that predicate.

## Tools

- `proptest`, already a dependency, as in
  `crates/langspan-core/tests/properties.rs`.
- Real processes, sockets and SQLite in tests, as `tests/landing.rs`,
  `tests/spool.rs` and `tests/messages/output.rs` use them.
- A bounded model checker such as Loom or TLA+ only after checking its fit
  and adding it through [dependencies and supply chain](../../../docs/engineering.md#dependencies-and-supply-chain).

## Examples

- Good: two landings queue. The test releases the first holder, shows the
  second gets its turn, then repeats with the holder killed to show expiry
  recovers.
- Bad: "agents are stuck, so add retries". Retries don't fix a cycle in the
  wait-for graph.
- Bad: one green run of a race test, reported as proof of freedom from
  races.

## Evidence and acceptance

- The written properties, their assumptions and their bounds.
- The schedules exercised, with counts, and every counterexample kept.
- Recovery and eventual progress shown under the stated assumptions.

## Continue, stop or escalate

- Continue with a different technique when one finds nothing: a model, a
  new generator or a different fault.
- Stop when each property is proved, bounded or has a counterexample.
- Escalate a property whose fix changes a protocol, a lease rule or an ADR.

## Failure modes

- Confusing safety with progress.
- Treating a stale snapshot as authoritative.
- Testing only the happy path.
- Sleeping in a test instead of waiting for an observed event.
