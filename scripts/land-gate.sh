#!/usr/bin/env sh
# The landing gate: what `langspan land COMMIT...` runs on exactly the result
# before it pushes (.langspan/land.json, ADR 0054). It runs every check CI
# runs on a pull request, as CI writes it (tests/land_gate_ci.rs fails when a
# workflow gains one this lacks), and the tests CI's full lane alone runs
# that once broke trunk: each check CI had and landing lacked let a failure
# through for hours on 28 November 2026. Each step's output is kept; the
# last line names the step that failed, after its real error.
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

# typescript-client.yml's steps. Chained with &&: `set -e` does not apply
# inside the `||` that step uses.
typescript() (
  cargo build --locked --bin langspan &&
    LANGSPAN_BIN=$(cd "$target" && pwd)/debug/langspan &&
    export LANGSPAN_BIN &&
    cd clients/typescript &&
    npm ci --ignore-scripts --no-audit --no-fund --silent &&
    npx --no-install tsc -p . &&
    node --test "test/*.test.ts" &&
    LANGSPAN_REQUIRE_TOOLS=1 node --test "test/package/*.test.ts"
)

step "fixed sleeps" python3 -I -B scripts/fixed-sleeps.py tests
step "architecture ratchets" python3 -I -B scripts/ratchets.py --check .
# Before the TypeScript step, whose node_modules the content check would scan.
step "content check" python3 -I -B scripts/content-check.py .
step "workflow audit" zizmor --offline .
# CI's own check, its pull-request lane: format, dependency policy,
# advisories, unused dependencies, both clippy passes, the docs and the fast
# tests with HOME at a foreign home.
step "CI's check, fast lane" env LANGSPAN_CHECK_LANE=fast sh scripts/check.sh
# CI's full lane only, so the fast lane above leaves them out.
step "ratchet and docs version tests" cargo nextest run --locked --test ratchets --test versions_in_docs \
  --status-level fail --final-status-level fail
step "benchmark dry runs" cargo nextest run --locked --profile ci --test benchmark_harness -E 'test(/^dry_run_/)' \
  --status-level fail --final-status-level fail
step "TypeScript client" typescript
echo "land-gate: passed"
