# Concurrent landing and promotion

Three landings compete for one push turn on `trunk`. A promotion can merge `main` into its branch, squash onto a newer `main`, and reach `trunk` through a later sync. That sync can move the target between a landing's gate and push. The landing then builds and checks a new candidate.

## Rust transitions at `f8894b55`

| Model action | Implementation |
| --- | --- |
| Join, Grant, ReleaseTurn | `crates/langspan-core/src/checks.rs::decide_take_turn` decides a request against the holder and eligible queue. `crates/langspan-core/src/checks/turn_queue.rs::waiting_for` preserves ticket order. `crates/langspan-core/src/checks.rs::decide_release_turn` releases the holder. |
| Build, Gate, Push | `src/landing.rs::attempt` fetches and combines after taking the turn. `src/landing.rs::readiness` looks up the combined tree and `src/landing.rs::run_check` records a gate result. `src/integrate.rs::push` pushes that commit without force. |
| OpenPromotion, MoveMain, SquashMerge, SyncTrunk, Placed | Git and the pull request supply commit identities, tree equality and ancestry. `src/landing/promote.rs::promoted` tries the recorded head, a matching tree in the integration history, then the pull request's own merge commit in that history. The last case places the original promotion head. |

## Bounds and results

One workspace, one target, three distinct tickets, one attempt per turn plus a retry if sync moves the target, one promotion, one squash, one sync and at most one further advance of `main`. Each change adds a distinct file. A tree is the set of those files. The integration history records reachable commits and their trees. The promotion can name the original head, a different commit with its tree, or a head that merged `main`. This permits independent checks of pushed content and of the promoted content present in history.

L4 assumes an eligible waiter keeps polling and every continuously enabled holder or front waiter eventually takes its next step. A gate can pass or fail. Either outcome eventually releases the turn under that assumption. The model covers a single landing per holder, with live tickets and turns. Ticket expiry, batching, process crashes, conflicting file changes, history rewrites during a push and Git transport failures are outside these bounds.

Run from this directory with `TLA2TOOLS` set to the absolute path of the [HookReceipts tools jar](../../hot-path/model/README.md), TLC2 2.19. GNU `timeout` bounds each run.

```sh
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Checked.cfg ConcurrentLandingPromotion.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config Witness.cfg ConcurrentLandingPromotion.tla
timeout -k 3s 540s java -Xmx1g -XX:+UseParallelGC -cp "$TLA2TOOLS" tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config BeforeFix.cfg ConcurrentLandingPromotion.tla
```

| Configuration | TLC2 2.19 on macOS arm64, one worker |
| --- | --- |
| Checked | 18,590 states generated, 8,942 distinct, depth 21. All six properties held in 3 seconds. |
| Witness | Removing the squash-ancestry guard violates L2 in six actions (exit 12, under 1 second). Land A, open a promotion with `main` merged into it, squash. Placement claims a file from `main` that the unsynced integration history lacks. |
| BeforeFix | Omitting the squash fallback violates L3 in eight actions (exit 12, 1 second). Land A, merge `main` into the promotion, advance `main`, squash, sync. The integration history contains the squash and all promoted files. The old rule still fails to place the head. |

Both counterexamples have a real Git regression. `a_squashed_promotion_with_main_merged_in_is_placed_by_its_merge_commit` checks the unsynced refusal, the original head after sync, and the listing of remaining work. The landing tests also exercise FIFO handoff and rechecking after the push target moves. [Regression and fix in 0a59075d](https://github.com/Langspan/LangSpan.dev/commit/0a59075db51742e90e978d8aa5bb6d0aaa143a3b), [landing tests](../../../../tests/landing.rs), and [invariants C9, C13 and L1–L4](../../../invariants.md).
