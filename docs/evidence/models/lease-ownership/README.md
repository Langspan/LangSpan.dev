# Lease ownership across a restart

Two sessions request manual leases on the same whole file. Either session can use either of two fresh request IDs. The coordinator commits one decision at a time. A replay reads the original admission and reports whether the lease is still valid at the time of the reply.

The [invariant inventory](../../../invariants.md) names four rules. C4 allows one manual lease on the file. C5 counts each end event and checks that a terminal lease keeps its record. S9 checks that a replay cannot report an old generation's grant as valid. C6 checks that observing a session leaves every lease intact and that each active write eventually ends.

## Rust transitions

Baseline `f8894b55`.

| Model action | Rust function |
| --- | --- |
| Grant the complete file set after checking its holders | `crates/langspan-core/src/admission.rs::decide_admit`, `crates/langspan-core/src/admission.rs::apply_lease_granted` |
| Complete the owner's current lease | `crates/langspan-core/src/admission.rs::decide_complete`, `crates/langspan-core/src/admission.rs::apply_lease_status` |
| Advance the clock to the next command and apply due expiry events | `crates/langspan-core/src/lib.rs::expiry_events` |
| Observe the session's process | `crates/langspan-core/src/sessions/process.rs::apply` |
| Boot into a new generation and invalidate active leases | `src/store.rs::open_with`, `crates/langspan-core/src/lib.rs::apply` |
| Check the validity of a replayed grant | `src/store.rs::lease_valid` |

The model covers the start that ends every lease: after a reboot or an update of the store. A lease that `lease_kept` carries over a restart is not modelled.

## Bounds and results

One workspace, one file, two grants in total and at most one restart. The clock ranges from 0 to 3 in each generation. Each grant lasts two ticks and can start only if its deadline fits. A tick represents a later command sweeping due leases. Weak fairness requires these ticks while the clock can advance. Sessions can re-register after restart. The model folds registration into the next grant. Repeated process observations can interleave with every action.

Run these commands from this directory with `TLA2TOOLS` set to the [same TLC 2.19 jar used for HookReceipts](../../hot-path/model/README.md).

```sh
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Checked.cfg LeaseOwnership.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Witness.cfg LeaseOwnership.tla
```

| Configuration | TLC 2.19 result with one worker |
| --- | --- |
| Checked | 24,384 distinct states, depth 14. All seven properties held. |
| Witness | Removing the free-file guard violated C4 after two grants at time 0. Session 1 held both manual leases until deadline 2. Exit 12. |

The witness corresponds to `a_sessions_own_active_lease_conflicts_with_a_new_acquisition`, which sends both requests to the real core and checks that the second returns a conflict. Separate Rust tests exercise restart against SQLite and process observations against live leases. [Manual admission](../../../../crates/langspan-core/tests/core/coordination.rs), [store restart](../../../../tests/quick/store_invariants.rs), [liveness observations](../../../../crates/langspan-core/tests/core/liveness.rs).

The check covers cooperative decisions and point-in-time replies. Filesystem operations after admission, physical durability and the interval before the next command sweeps expiry are outside the model. [ADR 0001](../../../adr/0001-local-coordination.md).
