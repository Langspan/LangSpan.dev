# When the dashboard counts an agent as active

On 28 November the dashboard showed zero active agents while six coding sessions were working in the checkout. The issue and the fix describe two ways an active session could disappear from this count. The original six-session database and event times are unavailable. [Issue #714](https://github.com/Langspan/LangSpan.dev/issues/714) and [historical fix](https://github.com/Langspan/LangSpan.dev/commit/dd4b9b1ac142607fb714aae7a59aa97e8b187bf1)

## Long command after a prompt

Register a session, deliver one prompt at 1,000 ms and read the dashboard 30 minutes and one millisecond later. With no intervening stop, its row should still be active and the active count should be one. Parent `edb705cc` returned zero. Child `dd4b9b1a` returned one. Restoring the parent's idle selection inside the fixed dashboard made all three checks fail, including the restart case. Restoring the fix made all three pass.

The reference uses accepted prompts and stops for two session IDs. The most recent event of either kind for each ID selects its horizon. An ordinary session counts through 30 minutes after its last observed activity. A session with a pending reply counts through two hours. Each generated sequence ends with a tool observation for each session. This fixes the age of both independently of which session last prompted. Dashboard reads must return one row per registered identity with the expected state and a correspondingly exact total. They must emit zero events and leave the input state unchanged.

The generated check runs 256 cases, up to sixteen ordered prompts and stops, both boundaries, one millisecond beyond each, and an additional sampled age up to six hours. A separate example reboots, reattaches the same identity and records a fresh step. Its previous reply must cease to extend its idle time. A new prompt must start extending it again. These are synchronous core transitions with a monotonic clock within each generation. They establish no wall-clock progress, process liveness or delivery guarantee.

```sh
PROPTEST_RNG_SEED=714 cargo test --locked -p langspan-core --test core dashboard::reply_age::
```

For a historical replay, copy `crates/langspan-core/tests/core/dashboard/reply_age.rs` to `crates/langspan-core/tests/dashboard/reply_age.rs` in each historical checkout, and append the following lines to that checkout's `crates/langspan-core/tests/dashboard.rs`. Give the parent and the child separate empty Cargo target directories. Run the same command in each.

```rust
#[path = "dashboard/reply_age.rs"]
mod reply_age;
```

## Faults the checks detect

On the historical fix `dd4b9b1a`, cargo-mutants enumerated 16 changes to `crates/langspan-core/src/replying.rs`. The generated two-session check detected 15. The survivor removed the boot transition that clears pending replies. The generated sequences contain no boots, so they could still pass with that change. The explicit restart and reattachment test failed on that mutation and passed on the unmodified historical fix. Together the two checks detected all 16 selected mutations. This count covers that file and revision.

With the replay tests installed on the historical fix, the following command exercises the generated and restart checks together in a disposable worktree.

```sh
PROPTEST_RNG_SEED=714 cargo mutants --in-place -p langspan-core -f crates/langspan-core/src/replying.rs --test-package langspan-core --cargo-arg=--test=dashboard -- reply_age::
```

## What the recorded reply state establishes

At `1b3d8527`, start with `State::default()` and consume any finite sequence of events for which `langspan_core::apply` returns success. A session belongs to `state.replying` exactly when its latest prompt, stop or end since the last boot was a prompt. This is an induction on accepted events. The default map is empty. A prompt inserts only the named session, a stop or end removes only that session, and a boot clears the map. Every other event leaves the map intact. These are all its mutations along this path. The core calls `replying::apply` after it accepts each event. The claim assumes allocation succeeds and the state changes only through that event stream.

For a current-generation local row with an activity timestamp, no exited or ended indication and no active edit, the dashboard then applies the 30-minute horizon to every session and the additional two-hour horizon to recorded replies. Both comparisons include the boundary. The age comes from the last observed step. No fairness assumption or event-count bound is needed for this source-level argument. A missing host event, an externally supplied snapshot, or a read during a later generation requires separate evidence. The dashboard cannot observe whether a quiet process is still computing.

## A checkout whose binding still points to its old path

A real coordinator, a Git checkout and a real prompt hook reproduce the deployment condition independently. Move the disposable checkout while the registered workspace still points to its old location. Its next prompt reports `workspace_conflict` and the dashboard counts zero active sessions. Run `langspan workspace move` with the new directory and deliver the prompt again. The hook reaches the coordinator and the dashboard counts one active session. Two independent launches passed. This exercises the native hook process and coordinator protocol. It uses a synthetic event in place of the original host session.

```sh
cargo test --locked --test coordinator -- --exact workspace_lifecycle::a_moved_checkouts_prompt_reaches_the_dashboard_after_the_binding_moves
```
