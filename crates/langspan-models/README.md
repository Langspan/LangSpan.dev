# Model checks over the real core

`tests/landing_model.rs` checks the landing push turn with [`stateright`](https://www.stateright.rs). The turn and its queue run through the real `langspan_core::decide`, `apply` and `expiry_events`. The landing attempt, its receipt and the remote are modeled in the test, because that code is in the `langspan` binary crate. The checks live in their own crate so that `stateright` is compiled only for this crate's tests and never for `langspan-core`'s.

Up to two landings (`LANGSPAN_MODEL_LANDERS`, 2 to 4) submit to one key. The default search explores every reachable state. It is bounded by three clock ticks, one keeper that stops renewing, and, when the fix is modeled, one outside write and one write timeout.

## Rust transitions at `5e88d3bf`

| Model action | Implementation |
| --- | --- |
| `Join`, `Poll` | Real `Command::TakeTurn` with a queue: `crates/langspan-core/src/checks.rs:1200` (`decide_take_turn`) and `crates/langspan-core/src/checks/turn_queue.rs:44` (`queue_for_turn`). The landing waits in `src/checks/landing.rs:1055` (`wait_for_turn`). |
| `RenewStart`, `RenewPush` | Real `Command::TakeTurn` with `turn_id` (`crates/langspan-core/src/checks.rs:1247-1266`, `turn_lost` at `:1251`), called from `src/checks/landing.rs:1270` and `:1343`. A lost turn becomes `Transient` at `src/checks/landing.rs:505-508`. |
| `RenewStart` fetch and merge | `src/checks/landing.rs:1271` (`fetch_and_combine`); nothing to land at `:1280`. The gate is assumed to pass. |
| `RenewPush` pending write | `batch.pushing` at `src/checks/landing.rs:1361` saves the base, candidate and pending write before the remote write (`src/checks/landing/submission_batch_run.rs:141-149`). |
| `Write` | A plain, non-forced write (`src/checks/integrate/transport.rs:105`). Accepted: `batch.confirmed`, landed (`src/checks/landing.rs:1415`). Non-fast-forward: `Moved` (`:1452`), then the next attempt, or `GaveUp` after `MAX_LANDING_ATTEMPTS` (`:1455`). |
| `WriteTimeout` | A transport error and the settling query at `src/checks/landing.rs:1370-1410`: the candidate is on the remote (landed, `:1377`), the remote is still at the base (`NotPushed`, `:1382`, retried as `Transient`, `src/checks/landing/submission_owner.rs:175`), or neither (`PushUnknown`, `:1392`). |
| `KeeperExit` | The renewal thread stops (`src/checks/landing/hold.rs:53`, `:75-76`). The attempt itself still runs. |
| `Tick` | Live keepers renew (`src/checks/landing/hold.rs:48-77`), the clock moves past half a turn deadline, the real `expiry_events` (`crates/langspan-core/src/lib.rs:1450`) are applied, and waiting landings ask again. |
| Turn release | Real `Command::ReleaseTurn` (`crates/langspan-core/src/checks.rs:1382`) after the attempt returns (`src/checks/landing/turn.rs:156-171`). |
| `Recover` | `recover_push` at the start of each owner run (`src/checks/landing/submission_owner.rs:145`, `src/checks/landing/submission.rs:315`): landed if the candidate is an ancestor of the remote tip (`:337`), land again if the tip is the saved base (`:392`), otherwise `push_unknown` (`:400`). |
| Owner runs | `Transient` ends the owner run (`src/checks/landing/submission_owner.rs:127`), and the supervisor runs it again, three times at most (`:6`, `:35`). After the last one, `fail` (`:61`) runs `recover_push`, then marks `push_unknown` if a pending write remains and the turn is held (`:74`), and `failed` otherwise. |
| `OutsideWrite` | A writer outside the coordinator advances the remote. |

## Properties

| Property | Kind |
| --- | --- |
| One write per remote generation: no two accepted writes share a base. | Safety |
| A landing is reported landed only with its candidate on the remote. | Safety |
| At most one landing holds the turn with a live keeper. | Safety |
| A write that timed out keeps its pending write until `recover_push` has settled it. | Safety |
| Every landing ends landed or with a definite outcome other than `push_unknown`, unless a write timed out. | Liveness |
| `recover_push` settles a write that timed out. | Reachability |

## Results

| Model | Result (macOS arm64, debug build) |
| --- | --- |
| Today's code, two landings | The liveness property fails with issue #1385: B takes the turn and its keeper stops, A is granted the turn after it expires and lands, B's write is rejected (`Moved`), B's renewal fails with `turn_lost`, and the next owner run's `recover_push` ends B as `push_unknown`. Safety holds. 3,119 states, 1,474 distinct, in under 0.1 s. |
| The fix, two landings | Clearing the pending write only on a non-fast-forward rejection: every property holds, and a timed-out write is still settled by `recover_push`. 74,679 states, 32,270 distinct, depth 28, in about 1 s. |
| Three landings (`LANGSPAN_MODEL_LANDERS=3`) | Today's code: #1385 found, 17,342 distinct states in 0.7 s. The fix: every property holds, 626,572 distinct states in 25 s. |

Daemon restarts, gate failures, a refused write with the remote unmoved, promotion and the follower are outside these bounds.
