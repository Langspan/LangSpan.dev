# Receipt ordering for two hook registrations

The scoped safety property is that every acknowledged request has a durable receipt. Progress means both requests eventually receive an answer if the client retries after a crash, the server resumes, and delivery, flushing and reply each run when continuously enabled. The model has one client, two distinct request IDs, one serialized writer, no corruption and at most one crash. A flush is atomic. These conditions abstract SQLite WAL with synchronous FULL at the commit boundary. Power loss and filesystem correctness are environmental assumptions.

At baseline b65d3f87, src/client.rs sends one ordinary frame per connection and waits for the answer. src/daemon/connection.rs handles one ordinary local request before closing that connection. src/store.rs commits each registration receipt before returning its execution. The model asks whether changing that ordering preserves the receipt and retry contract. It does not establish a refinement from the Rust implementation or model admission and later file writes.

Use a TLA+ tools jar that reports TLC2 2.19, one worker, and a writable directory for TLC's states.

```sh
cd docs/evidence/hot-path/model
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Durable.cfg HookReceipts.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Deferred.cfg HookReceipts.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Wait.cfg HookReceipts.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Pipeline.cfg HookReceipts.tla
```

| Configuration | Exhaustive result within the bounds |
| --- | --- |
| Durable | 14 distinct states. Both properties held. |
| Deferred | Receive request 1, acknowledge it, crash before the flush. The reply survives in the client's history and its receipt is missing. |
| Wait | Four distinct states. After receiving request 1, the server can wait for 2 while the client waits for reply 1. The progress property failed. |
| Pipeline | 16 distinct states. Both properties held when both requests could be offered before either reply. |

For a reachability witness, replace the checked invariant in Durable.cfg or Pipeline.cfg with NeverFinishedAfterCrash. Both intentionally fail with crashed true and both IDs in durable and acked. This witness allows the crash after both replies. The deferred trace separately reaches a crash before persistence. The model leaves multiple clients, repeated crashes, finite deadlines and physical storage behavior open. The integration test in tests/coordinator/storage_faults.rs and the receipt tests exercise separate parts of the implementation.

Interrupted.cfg restricts the crash to a nonempty pending set before any receipt becomes durable. TLC found a trace that receives a request, crashes, receives both after restart, flushes and replies to both. The expected invariant failure proves that this recovery schedule is reachable within the model. Run it with the same command and -config Interrupted.cfg.
