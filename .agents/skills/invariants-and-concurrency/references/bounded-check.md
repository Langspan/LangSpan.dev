# Worked bounded check

The [interface-hold model](../../../../crates/langspan-core/tests/interface_hold_model.rs)
asks whether an uninformed session can write a file that depends on a changed
symbol. Run `cargo test --locked -p langspan-core --test interface_hold_model`.
Record the revision, depth, number of sessions, files and worktrees, and the
test count. The checker replays real core decisions against a separate event
ledger. Preserve a shortest failing action trace. An exhaustive pass within
that model leaves longer histories, unmodeled transitions and scheduler
fairness open. A progress proof would also need an explicit assumption that
an eligible waiter is eventually scheduled. For a smaller symbolic claim,
the [Kani waiter example](../../../../docs/evidence/hot-path/kani/README.md)
pins the extracted predicate, fixed generation and deadlines, and the
unwinding bound. Its result applies to that predicate.
