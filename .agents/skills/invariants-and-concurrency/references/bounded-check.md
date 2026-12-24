# Worked bounded check

For the [interface-hold model](../../../../crates/langspan-core/tests/core/interface_hold_model.rs),
record the revision, depth, number of sessions, files and worktrees, and the
test count. Preserve a shortest failing action trace. An exhaustive pass within
that model leaves longer histories, unmodeled transitions and scheduler
fairness open. A progress proof would also need an explicit assumption that
an eligible waiter is eventually scheduled. For a smaller symbolic claim,
the [Kani waiter example](../../../../docs/evidence/hot-path/kani/README.md)
pins the extracted predicate, fixed generation and deadlines, and the
unwinding bound. Its result applies to that predicate.
