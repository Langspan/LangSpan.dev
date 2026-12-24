# Conflicting edits and interface holds

Two sessions each request their own file and then both files in one host tool call. Each can still hold its first lease when it requests the second. If both hold their first file, each request waits for the other holder. Session 1 can publish one interface notice listing file 2 before or after any grant.

The [invariant inventory](../../../invariants.md) names the checks. C4 compares each new grant with every peer lease active just before admission. C14 checks that session 2 had already been told when a grant touches the listed file. A conflicting retry leaves the pending request in place. Once free of conflicts, the first uninformed retry tells the session and refuses the write. A briefing can also tell it. C6 checks that every granted hold ends and that a mutual wait eventually breaks when at least one session can proceed or has ended.

## Rust transitions

Baseline `f8894b55`.

| Model action | Rust function |
| --- | --- |
| Compare the complete request with active holders, then check notices | `crates/langspan-core/src/admission.rs::holders_of`, `crates/langspan-core/src/admission.rs::decide_admit`, `crates/langspan-core/src/notices/delivery.rs::interface_hold` |
| Publish the notice and record when a session was told | `crates/langspan-core/src/notices.rs::apply_interface_changed`, `crates/langspan-core/src/notices.rs::apply_interface_notices_told` |
| Release one lease or sweep all due leases | `crates/langspan-core/src/admission.rs::decide_complete`, `crates/langspan-core/src/lib.rs::expiry_events` |
| Release the session's open tool calls on stop | `crates/langspan-core/src/sessions.rs::decide_session_stop` |
| End the session | `crates/langspan-core/src/sessions.rs::decide_session_end` |

## Bounds and results

One physical workspace, two whole files, four distinct calls, one generation and one notice within the briefing horizon. Each grant lasts two ticks. Stop releases that session's tool leases. A bare session end cancels its pending request in the model and leaves existing leases to expire. Each tick represents a later coordinator command sweeping due leases. Weak fairness requires ticks while any lease remains open. Progress needs neither a voluntary release nor a successful retry. A later retry's chance of winning under unbounded new arrivals is outside this check.

Run these commands from this directory with `TLA2TOOLS` set to the [same TLC 2.19 jar used for HookReceipts](../../hot-path/model/README.md).

```sh
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Checked.cfg ConflictingEdits.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config Witness.cfg ConflictingEdits.tla
java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -config StoppedClock.cfg ConflictingEdits.tla
```

| Configuration | TLC 2.19 result with one worker |
| --- | --- |
| Checked | 876 distinct states, depth 12. Both admission checks and both progress properties held. |
| Witness | Removing the notice guard violated C14. Session 1 published, then session 2 acquired file 2 while still uninformed. Exit 13. |
| StoppedClock | Removing clock fairness allowed a permanent mutual wait. Each session held its own file and needed both. The clock stopped before either expiry. Exit 13. |

The real core holds the first uninformed write and admits its retry in `a_dependent_write_is_held_once_with_the_change_and_its_retry_is_admitted`. The stopped-clock trace identifies the environmental assumption for C6. In `expiration_is_explicit_and_deadline_is_exclusive`, no expiry is due before the deadline and the event is due exactly at it. [Interface regression test](../../../../crates/langspan-core/tests/core/interface_hold.rs), [deadline regression test](../../../../crates/langspan-core/tests/core/coordination.rs).

The model checks whole-file cooperative admission. The Rust tests separately cover unlisted calls to changed names, newer notices and disjoint regions. [Interface checks](../../../../crates/langspan-core/tests/core/interface_hold_model.rs), [region checks](../../../../crates/langspan-core/tests/core/regions.rs).
