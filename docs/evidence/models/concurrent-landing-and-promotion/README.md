# Concurrent landing and promotion

Three landings and a promotion share one push turn on `trunk`. A promotion can merge `main` into its branch and squash onto a newer `main`. To bring the squash back to `trunk`, promotion waits its turn, fetches the tip, and gates the combined tree. A writer outside the coordinator can advance the remote target between a gate and its push.

## Rust transitions at `f8894b55`

| Model action | Implementation |
| --- | --- |
| Join, Grant, ReleaseTurn | `crates/langspan-core/src/checks.rs::decide_take_turn` decides a request against the holder and eligible queue. `crates/langspan-core/src/checks/turn_queue.rs::waiting_for` preserves ticket order. `crates/langspan-core/src/checks.rs::decide_release_turn` releases the holder. |
| Build, Gate, Push | `src/checks/landing.rs::attempt` fetches and combines after taking the turn. `src/checks/landing.rs::readiness` looks up the combined tree and `src/checks/landing.rs::run_check` records a gate result. `src/checks/integrate/transport.rs::push` pushes that commit without force. |
| Build, Gate, Push for promotion | `src/checks/landing/promote.rs::merge_back` fetches both tips under the turn. When the merge changes the integration tree, `src/checks/landing/promote_merge_back_gate.rs::failed_log` gates that commit, returning the retained log on failure, before the push. |
| OpenPromotion, MoveMain, SquashMerge, Placed | Git and the pull request supply commit identities, tree equality and ancestry. `src/checks/landing/promote.rs::promoted` tries the recorded head, a matching tree in the integration history, then the pull request's own merge commit in that history. The last case places the original promotion head. |

## Bounds and results

One workspace, one target, three landings, one promotion, one squash and at most one merge-back. Both `main` and the remote integration target can advance once independently. If the target moves after the gate, a landing rebuilds and checks the new tree. A merge-back instead releases the turn without pushing. Each change adds a distinct file. A tree is the set of those files. The integration history records reachable commits and their trees. The promotion can name the original head, a different commit with its tree, or a head that merged `main`. Every modeled merge-back adds a file from `main`; the unchanged-tree optimization is outside this bound.

L4 assumes an eligible waiter keeps polling and every continuously enabled holder or front waiter eventually takes its next step. A gate can pass or fail. Either outcome eventually releases the turn under that assumption. The model covers a single landing per holder, with live tickets and turns. Ticket expiry, batching, process crashes, conflicting file changes, history rewrites during a push and Git transport failures are outside these bounds.

Run from this directory with `TLA2TOOLS` set to the absolute path of the [HookReceipts tools jar](../../hot-path/model/README.md), TLC2 2.19. GNU `timeout` bounds each run.

```sh
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Checked.cfg ConcurrentLandingPromotion.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Witness.cfg ConcurrentLandingPromotion.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config BeforeFix.cfg ConcurrentLandingPromotion.tla
```

| Configuration | TLC2 2.19 on macOS arm64, one worker |
| --- | --- |
| Checked | 167,602 states generated, 74,507 distinct, depth 28. All six properties held in 11 seconds. |
| Witness | Removing the squash-ancestry guard violates L2 in six actions (exit 12, under 1 second). Land A, open a promotion with `main` merged into it, squash. Placement claims a file from `main` that the unsynced integration history lacks. |
| BeforeFix | Omitting the squash fallback violates L3 in twelve actions (exit 12, 1 second). Land A and release its turn. Merge `main` into the promotion, advance `main`, then squash. The merge-back takes the turn, builds, gates and pushes. The integration history contains the squash and all promoted files. The old rule still fails to place the head. |

Both counterexamples have a real Git regression. `a_squashed_promotion_with_main_merged_in_is_placed_by_its_merge_commit` checks the unsynced refusal, the original head after sync, and the listing of remaining work. The landing tests also exercise FIFO handoff and rechecking after the push target moves. [Regression and fix in 0a59075d](https://github.com/Langspan/LangSpan.dev/commit/0a59075db51742e90e978d8aa5bb6d0aaa143a3b), [landing tests](../../../../tests/landing.rs), and [invariants C9, C13 and L1–L4](../../../invariants.md).

At model revision `de04ca62`, applying L1 to every coordinated target update found a seven-action counterexample. A landing pushed, then promotion opened, squashed and synced while the landing still held the turn. That trace exposed a missing turn and gate in the model. The Rust merge-back takes the turn and checks the changed tree. The regression `a_merge_back_the_gate_fails_on_is_not_pushed` verifies that the remote tip stays put when that gate fails. [Merge-back tests](../../../../tests/promote_merge_back.rs).
