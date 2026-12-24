# What two holders can observe about one landing turn

The reference has one slot for a workspace and branch. It holds a ticket until release, its deadline or a generation change. Each caller remembers the last ticket it acquired. A new acquisition gets a fresh ID. A renewal succeeds only while the remembered ticket occupies the slot. A delayed release for an earlier ticket cannot clear a newer occupant.

At b65d3f87017169ce0c6fc74cb543a91f991779b5 the harness compares the actual core command result, the recorded holder, deadline and generation after each transition. It runs `decide`, applies the returned events, and runs the production expiry events at every clock tick. A simulated restart applies the production Booted event. Every one of the 32,768 length-five schedules over the eight operations passed, including all their prefixes. The surrounding turns integration binary passed all 13 tests.

The operations are acquire, renew and release for either of two clients, advance time by one millisecond, and start a new generation. The absolute clock starts at zero and TTL is two milliseconds throughout. The scope has a single serialized writer, one registered workspace, one branch, immediate command delivery, fresh request IDs and no queued acquisition. Every modeled client can keep its old ticket through restart. There is no scheduler fairness requirement for this safety check.

The enumerated schedules include A acquires, B asks, two ticks elapse, B acquires. Another reaches A acquires, restart, B acquires, A releases its old ticket, B renews. A third reaches A acquires, one tick, A renews, one tick, B asks while A still holds. These paths check expiry, a delayed action and extension. Separate existing tests in the same binary cover waiting order, cancellation, silence and restart. Transport retries, real Git updates, process crashes and database recovery are outside this harness. An observed turn is a coordinator decision. An external ref update is a later operation with its own outcome.

```sh
cargo test --locked -p langspan-core --test core turns::
```
