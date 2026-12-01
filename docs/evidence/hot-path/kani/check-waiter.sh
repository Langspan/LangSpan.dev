#!/bin/sh
# Run from the repository root. Artifacts go under the directory supplied.
set -eu
revision=${1:?supply a Git revision}
out=${2:?supply a disposable directory}
mkdir -p "$out"
git show "$revision:crates/langspan-core/src/checks.rs" > "$out/checks.rs"
git show "$revision:crates/langspan-core/src/checks/turn_queue.rs" > "$out/turn_queue.rs"
sed -n '/^pub struct TurnWaiter {/,/^}/p' "$out/checks.rs" > "$out/waiter.rs"
sed -n '/^pub(crate) fn still_waiting(/,/^}/p' "$out/turn_queue.rs" >> "$out/waiter.rs"
cat docs/evidence/hot-path/kani/waiter-harness.rs >> "$out/waiter.rs"
cd "$out"
kani --harness a_waiter_cannot_reappear_without_renewal waiter.rs
