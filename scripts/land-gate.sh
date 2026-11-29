#!/usr/bin/env sh
# The landing gate: what `langspan land COMMIT...` runs on exactly the result
# before it pushes (.langspan/land.json, ADR 0054). It runs the checks CI runs
# on a pull request, each lesson of 28 November 2026 a step: a check CI has and
# landing lacked let a failure through for hours. Whole workspace, every crate
# and the TypeScript client. Each step's output is kept; the last line names
# the step that failed, after its real error.
#
# Build output is shared through the caller's environment (CARGO_TARGET_DIR,
# RUSTC_WRAPPER), which the gate inherits; it runs from the result's top.
set -eu
target=${CARGO_TARGET_DIR:-target}

step() {
  name=$1
  shift
  echo "land-gate: $name"
  "$@" || {
    status=$?
    echo "land-gate: $name failed (exit $status)"
    exit "$status"
  }
}

# Chained with &&: `set -e` does not apply inside the `||` that step uses.
typescript() (
  cargo build --locked --bin langspan -q &&
    bin=$(cd "$target" && pwd)/debug/langspan &&
    cd clients/typescript &&
    npm ci --ignore-scripts --no-audit --no-fund --silent &&
    npx --no-install tsc -p . &&
    LANGSPAN_BIN=$bin node --test "test/*.test.ts"
)

step "format" cargo fmt --all -- --check
step "fixed sleeps" python3 -I -B scripts/fixed-sleeps.py tests
step "architecture ratchets" python3 -I -B scripts/ratchets.py --check .
# Before the TypeScript step, whose node_modules the content check would scan.
step "content check" python3 -I -B scripts/content-check.py .
step "clippy" cargo clippy --workspace --all-targets --locked -q -- -D warnings
step "clippy outside tests" cargo clippy --workspace --lib --bins --locked -q -- -D warnings \
  -D clippy::unwrap_used -D clippy::expect_used -D clippy::panic \
  -D clippy::unreachable -D clippy::unimplemented
# CI's full lane only, so the fast tests below leave them out.
step "ratchet and docs version tests" cargo nextest run --locked --test ratchets --test versions_in_docs \
  --status-level fail --final-status-level fail
step "fast tests" cargo nextest run --locked --workspace --profile ci-fast --no-fail-fast \
  --status-level fail --final-status-level fail
step "TypeScript client" typescript
echo "land-gate: passed"
