# Embedding the coordination protocol

A tool that isn't one of LangSpan's hook adapters can link the reference
engine, `langspan-core`, and run decisions itself.
[ADR 0043](../adr/0043-coordination-protocol.md#clients) decides this, and
[the specification](README.md) defines the frames.

## Embed the reference engine

A Rust host can link `langspan-core` and decide commands itself, with its own
store. The core is pure: it reads no clock, no randomness and no file.

- `decide(&state, &command, request_id, now_ms)` returns a `Decision`: the
  events and the outcome. It doesn't change the state.
- `apply(&mut state, &event)` folds one event into the state.
- `expiry_events(&state, now_ms)` returns the `lease_expired` events due at
  `now_ms`, in lease ID order.

The host must keep these rules, or another coordinator replaying its log
answers differently:

1. Keep one writer. Decide and commit one command at a time.
2. Before each decision, commit `expiry_events` for the request's time.
3. Persist the decision's events, in order, before you apply them. Give each
   event the next sequence number.
4. Start each run of the host with a `booted` event of a new generation.
5. Keep request IDs and their outcomes. A command retried under the same
   request ID gets the recorded outcome, not a second decision. The core
   leaves this to the store.
6. Answer the commands that `Command::route` sends elsewhere (`Route::Store`,
   `Route::Index` and `Route::Internal`) yourself, or refuse them. `decide`
   refuses them.
7. To rebuild the state, start from `State::default()` and apply every stored
   event in sequence order.

An embedding holds the whole state in its own process and grants itself
everything. It is a separate coordinator, not a client of a running daemon.

[`crates/langspan-core/tests/core/embedding.rs`](../../crates/langspan-core/tests/core/embedding.rs)
is a minimal host. It registers a workspace and two sessions, admits a path
for one session, refuses it to the other, logs the lease's expiry before
admitting the second session, and replays its log to the same state.

[The protocol specification](README.md) defines the frames and has scenario
vectors. `tests/protocol_conformance.rs` replays them through the reference
core in process. To check an embedding, put it behind an adapter and run
[the conformance suite](README.md#conformance-suite):
`langspan conformance run docs/protocol/vectors -- YOUR-ADAPTER`. The
reference adapter (`src/cli/conformance/reference.rs`) is such a host: it
keeps the rules above, with the request IDs and their outcomes in memory.
