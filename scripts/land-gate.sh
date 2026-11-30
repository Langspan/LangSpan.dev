#!/usr/bin/env sh
# The landing gate: what `langspan land COMMIT...` runs on exactly the result
# before it pushes (.langspan/land.json, ADR 0054). It runs every check CI
# runs on a pull request, as CI writes it (tests/land_gate_ci.rs fails when a
# workflow gains one this lacks), and CI's full lane, which the merge queue
# and main run: each check CI had and landing lacked let a failure through
# for hours on 28 and 29 November 2026. Each step's output is kept; the
# last line names the step that failed, after its real error.
#
# Build output is shared through the caller's environment (CARGO_TARGET_DIR,
# RUSTC_WRAPPER), which the gate inherits; it runs from the result's top.
# Each landing gets a new checkout, so without a target outside it every
# landing builds the workspace and its dependencies from nothing.
# LANGSPAN_GATE_TARGET_DIR names a target for the gate alone, apart from the
# one sessions build in; landings on a branch take turns, so one at a time
# uses it.
#
# A failure trunk already has doesn't refuse a landing (issue #877):
# `langspan land` sets LANGSPAN_GATE_FAILURES, and when the only failures
# are tests, they are named there, the other steps still run, and the gate
# fails with them named. Any other failure empties the file, so it is
# refused as before. With LANGSPAN_GATE_ONLY, on the base, only the tests
# that file names run.
set -eu
failures=${LANGSPAN_GATE_FAILURES:-}
if [ -n "$failures" ]; then : >"$failures"; fi
named=
if [ -n "${LANGSPAN_GATE_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$LANGSPAN_GATE_TARGET_DIR
  export CARGO_TARGET_DIR
fi
target=${CARGO_TARGET_DIR:-target}

step() {
  name=$1
  shift
  echo "land-gate: $name"
  "$@" || {
    status=$?
    if [ "$status" = 86 ] && [ -n "$failures" ] && [ -s "$failures" ]; then
      echo "land-gate: $name failed only on the tests named in $failures; the other steps go on"
      named=yes
      return 0
    fi
    echo "land-gate: $name failed (exit $status)"
    if [ -n "$failures" ]; then : >"$failures"; fi
    exit "$status"
  }
}

# The base, asked which of a landing's failed tests it fails too.
if [ -n "${LANGSPAN_GATE_ONLY:-}" ]; then
  filter=$(sh scripts/gate-tests.sh filter "$LANGSPAN_GATE_ONLY")
  step "the named tests" env NEXTEST_PROFILE=default NEXTEST_RETRIES=2 \
    sh scripts/test-foreign-home.sh --no-tests=pass -E "$filter"
  if [ -n "$named" ]; then exit 1; fi
  echo "land-gate: passed"
  exit 0
fi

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
# GitHub rejects a workflow that doesn't parse and runs none of its jobs, so
# its required checks never report (30 November 2026: a step's `if: !(...)`
# read as a YAML tag). actionlint checks the hand-written workflows' syntax
# and expressions; the generated `.lock.yml` ones use keys it doesn't know
# yet, and shellcheck's advice is left to review.
workflow_lint() (
  files=$(ls .github/workflows/*.yml | grep -v '\.lock\.yml$')
  # shellcheck disable=SC2086 # workflow file names have no spaces
  actionlint -shellcheck= $files
)
step "workflow lint" workflow_lint
# CI's own check, its full lane: format, dependency policy, advisories,
# unused dependencies, both clippy passes over the workspace, the docs,
# every test of the workspace under nextest's default profile with HOME at a
# foreign home (the benchmark dry runs included) and the demonstration.
# Every setting is given, so one the landing inherits cannot narrow it. The
# release build is left out, as CI does except at night. A failed test gets
# two more tries, as in CI's full lane, so load on a shared machine does not
# refuse a landing; a test that fails every try still does.
step "CI's check, full lane" env LANGSPAN_CHECK_LANE=full LANGSPAN_CHECK_LINT=true \
  LANGSPAN_CHECK_PORTABLE=true LANGSPAN_CHECK_RELEASE=false NEXTEST_PROFILE=default \
  NEXTEST_RETRIES=2 sh scripts/check.sh
step "TypeScript client" typescript
if [ -n "$named" ]; then
  echo "land-gate: failed on the tests named in $failures alone"
  exit 1
fi
echo "land-gate: passed"
