# Model checks over the real core

`tests/landing_model.rs` checks the landing push turn with [`stateright`](https://www.stateright.rs). The turn and its queue run through the real `langspan_core::decide`, `apply` and `expiry_events`. The landing attempt, its receipt and the remote are modeled in the test, because that code is in the `langspan` binary crate. The checks live in their own crate so that `stateright` is compiled only for this crate's tests and never for `langspan-core`'s.

Up to two landings (`LANGSPAN_MODEL_LANDERS`, 2 to 4) submit to one key. The default search explores every reachable state. It is bounded by three clock ticks, one keeper that stops renewing, one outside write and one write timeout. The model follows the code with the #1385 fix; `before_fix` restores the earlier behavior for the documented counterexample.

## Where it runs

The full lane builds and runs it with two landings. `.github/workflows/dst-nightly.yml` runs it with three every night on main, and with two on a pull request that changes the landing code or this crate, since the pull request fast lane never builds this crate. The same workflow runs the seeded simulations at 100,000 seeds each, in six shards (`LANGSPAN_DST_SEED_START`, `LANGSPAN_DST_SEEDS`).

## Rust transitions with the #1385 fix

| Model action | Implementation |
| --- | --- |
| `Join`, `Poll` | Real `Command::TakeTurn` with a queue: `crates/langspan-core/src/checks.rs:1200` (`decide_take_turn`) and `crates/langspan-core/src/checks/turn_queue.rs:44` (`queue_for_turn`). The landing waits in `src/checks/landing.rs:1066` (`wait_for_turn`). |
| `RenewStart`, `RenewPush` | Real `Command::TakeTurn` with `turn_id` (`crates/langspan-core/src/checks.rs:1247-1266`, `turn_lost` at `:1251`), called from `src/checks/landing.rs:1281` and `:1354`. A lost turn becomes `Transient` at `src/checks/landing.rs:506-510`. |
| `RenewStart` fetch and merge | `src/checks/landing.rs:1282` (`fetch_and_combine`); nothing to land at `:1291`. The gate is assumed to pass. |
| `RenewPush` pending write | `batch.pushing` at `src/checks/landing.rs:1372` saves the base, candidate and pending write before the remote write (`src/checks/landing/submission_batch_run.rs:150-158`). |
| `Write` | A plain, non-forced write (`src/checks/integrate/transport.rs:105`). Accepted: `batch.confirmed`, landed (`src/checks/landing.rs:1454`). Non-fast-forward: Git's own stale rejection (`Refusal::stale`, `src/checks/integrate/transport.rs:119`) with the candidate absent from the remote tip read afterwards (`src/checks/landing.rs:1441`) clears the pending write in every receipt of the batch (`:1445`, `BatchRun::refused` in `src/checks/landing/submission_batch_run.rs:170`), then `Moved` (`src/checks/landing.rs:1447`) and the next attempt, or `GaveUp` after `MAX_LANDING_ATTEMPTS` (`:1477`). |
| `WriteTimeout` | A transport error and the settling query at `src/checks/landing.rs:1381-1422`: the candidate is on the remote (landed, `:1387`), the remote is still at the base (`NotPushed`, `:1391`, retried as `Transient`, `src/checks/landing/submission_owner.rs:175`), or neither (`PushUnknown`, `src/checks/landing.rs:1402`). None of them clears the pending write. |
| `KeeperExit` | The renewal thread stops (`src/checks/landing/hold.rs:53`, `:75-76`). The attempt itself still runs. |
| `Tick` | Live keepers renew (`src/checks/landing/hold.rs:48-77`), the clock moves past half a turn deadline, the real `expiry_events` (`crates/langspan-core/src/lib.rs:1450`) are applied, and waiting landings ask again. |
| Turn release | Real `Command::ReleaseTurn` (`crates/langspan-core/src/checks.rs:1382`) after the attempt returns (`src/checks/landing/turn.rs:156-171`). |
| `Recover` | `recover_push` at the start of each owner run (`src/checks/landing/submission_owner.rs:145`, `src/checks/landing/submission.rs:318`): landed if the candidate is an ancestor of the remote tip (`:340`), land again if the tip is the saved base (`:395`), otherwise `push_unknown` (`:403`). |
| Owner runs | `Transient` ends the owner run (`src/checks/landing/submission_owner.rs:127`), and the supervisor runs it again, three times at most (`:6`, `:35`). After the last one, `fail` (`:61`) runs `recover_push`, then marks `push_unknown` if a pending write remains and the turn is held (`:74`), and `failed` otherwise. |
| `OutsideWrite` | A writer outside the coordinator advances the remote. |

## Properties

| Property | Kind |
| --- | --- |
| One write per remote generation: no two accepted writes share a base. | Safety |
| A landing is reported landed only with its candidate on the remote. | Safety |
| A landing whose keeper is live is the core's turn holder. | Safety |
| A write that timed out keeps its pending write until `recover_push` has settled it. | Safety |
| Every landing whose own write never timed out ends landed. | Liveness |
| `recover_push` settles a write that timed out. | Reachability |

## Results

| Model | Result (macOS arm64, debug build) |
| --- | --- |
| Before the fix (`before_fix`), two landings | The liveness property fails with issue #1385: B takes the turn and its keeper stops, A is granted the turn after it expires and lands, B's write is rejected (`Moved`), B's renewal fails with `turn_lost`, and the next owner run's `recover_push` ends B as `push_unknown`. Safety holds. 3,119 states, 1,474 distinct, in under 0.1 s. |
| The fixed code (default), two landings | Clearing the pending write only on a non-fast-forward rejection: every property holds, every landing whose own write never timed out lands, and a timed-out write is still settled by `recover_push`. 74,767 states, 32,490 distinct, depth 28, in about 1 s. |
| Three landings (`LANGSPAN_MODEL_LANDERS=3`) | Before the fix: #1385 found, 17,342 distinct states in 0.7 s. The fixed code: every property holds, 642,256 distinct states in 27 s. |

## Not modeled

- Batching. `BatchRun.submissions` writes the pending write into every receipt of a batch (`src/checks/landing/submission_batch_run.rs:150-158`), and `batch::settle` (`src/checks/landing/batch.rs:337`) makes several runs under one turn. The model has one receipt per landing; the Rust clears every receipt of the batch, which `tests/land/land_gate/refused.rs` checks.
- Daemon restarts. A restart clears every turn, which is a second route to #1385: the next renewal fails with `turn_lost` after a `Moved` write. The fix covers it, because it clears the pending write at the rejection, whatever ends the turn afterwards.
- A failed write whose candidate is on the remote anyway. The Rust records it landed (`src/checks/landing.rs:1451`) and keeps the pending write; the model's writes either apply or are rejected.
- A write that applies after the settling query saw the remote at the base. So the `RenewStart` branch for a change already on the remote (nothing to land) is unreachable here.
- Gate failures, a refused write with the remote unmoved, promotion and the follower.

## How the fix classifies `Moved`

`push_candidate` treats any non-zero exit that isn't a transport error as a refusal (`src/checks/integrate/transport.rs:112-121`), and `attempt` calls it `Moved` whenever the remote tip differs from the base. The fix clears the pending write only when Git's own output reports a stale rejection (a `! [rejected]` line ending in `(non-fast-forward)`, `(fetch first)` or `(stale info)`, or Git's `hint: Updates were rejected because` advice, never a `remote:` line) and the candidate is not an ancestor of the remote tip read afterwards. `push_candidate` keeps only the last six lines of Git's output, which can drop the `! [rejected]` line behind the advice; in another language or with the advice turned off, a stale rejection is not recognized and the pending write is kept, as before the fix.

Counterexample traces are the path the breadth-first search last recorded for a property. They are deterministic with one thread, but stateright 0.31 does not promise they are the shortest.
