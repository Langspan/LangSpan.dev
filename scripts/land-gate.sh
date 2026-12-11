#!/usr/bin/env sh
# The landing gate: what `langspan land COMMIT...` runs on exactly the result
# before it pushes (.langspan/land.json, ADR 0054). Tier 1 runs bounded
# presubmit checks. With no argument this runs the full local suite.
# Each step's output is kept; the last line names the step that failed, after
# its real error.
#
# Build output is shared through the caller's environment (CARGO_TARGET_DIR,
# RUSTC_WRAPPER), which the gate inherits; it runs from the result's top.
# LANGSPAN_GATE_TARGET_DIR names a target for the gate alone, apart from the
# one sessions build in; landings on a branch take turns, so one at a time
# uses it.
#
# A failure the target branch already has doesn't refuse a landing (issue #877):
# `langspan land` sets LANGSPAN_GATE_FAILURES, and when the only failures
# are tests, they are named there, the other steps still run, and the gate
# fails with them named. Any other failure empties the file, so it is
# refused as before. With LANGSPAN_GATE_ONLY, on the base, only the tests
# that file names run.
set -eu
policy_scripts=$(CDPATH= cd -- "$(dirname "$0")" && pwd -P)
export LANGSPAN_GATE_POLICY="${policy_scripts%/*}"
failures=${LANGSPAN_GATE_FAILURES:-}
if [ -n "$failures" ]; then : >"$failures"; fi
named=
if [ -n "${LANGSPAN_GATE_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$LANGSPAN_GATE_TARGET_DIR
  export CARGO_TARGET_DIR
fi
case "${1:-}" in
  tier1)
    case ${SDKROOT+x}${SDKROOT:+y} in
      xy) LANGSPAN_CALLER_SDKROOT=set ;;
      x) LANGSPAN_CALLER_SDKROOT=empty ;;
      *) LANGSPAN_CALLER_SDKROOT= ;;
    esac
    export LANGSPAN_CALLER_SDKROOT
    exec python3 -I -B "$policy_scripts/land-tier1.py" ;;
  '') ;;
  *) echo "land-gate: unknown mode $1" >&2; exit 2 ;;
esac
target=${CARGO_TARGET_DIR:-target}
# Same shard count as check.yml's full lane (time:K/6).
shards=${LANGSPAN_GATE_SHARDS:-6}
# Cap each shard so six of them do not oversubscribe a laptop. CI's macOS
# shard jobs use 3 test threads each.
shard_threads=${LANGSPAN_GATE_TEST_THREADS:-3}
followers_before=$(mktemp "${TMPDIR:-/tmp}/langspan-followers.XXXXXX") || exit 1
LANGSPAN_TEST_SCRATCH_ROOT=$(mktemp -d /tmp/lXXX) || exit 1
export LANGSPAN_TEST_SCRATCH_ROOT
trap 'rm -f "$followers_before"; rm -rf "$LANGSPAN_TEST_SCRATCH_ROOT"' EXIT
stray_followers() {
  python3 -I -B "$policy_scripts/stray-followers.py" "$1" "$followers_before" "$LANGSPAN_TEST_SCRATCH_ROOT"
}
gate_checks_build='import runpy, sys; tier1 = runpy.run_path(sys.argv[1]); tier1["build_gate_checks"](timeout=600); print(tier1["gate_checks_binary"]())'
gate_checks() {
  gate_checks_binary=$(python3 -I -B -c "$gate_checks_build" "$policy_scripts/land-tier1.py") || return
  "$gate_checks_binary" "$@"
}

exec 3>&1
start_step() {
  echo "land-gate: $(date -u +%Y-%m-%dT%H:%M:%SZ) $1" >&3
}

run_step() {
  name=$1
  shift
  start_step "$name"
  "$@" || {
    run_status=$?
    echo "land-gate: $name failed (exit $run_status)"
    return "$run_status"
  }
}

step() {
  run_step "$@" || {
    status=$?
    if [ "$status" = 86 ] && [ -n "$failures" ] && [ -s "$failures" ]; then
      echo "land-gate: $name failed only on the tests named in $failures; the other steps go on"
      named=yes
      return 0
    fi
    if [ -n "$failures" ]; then : >"$failures"; fi
    exit "$status"
  }
}

# The base, asked which of a landing's failed tests it fails too.
if [ -n "${LANGSPAN_GATE_ONLY:-}" ]; then
  filter=$(sh "$policy_scripts/gate-tests.sh" filter "$LANGSPAN_GATE_ONLY")
  step "followers before the tests" stray_followers --record
  step "the named tests" env NEXTEST_PROFILE=default NEXTEST_RETRIES=0 \
    sh "$policy_scripts/test-foreign-home.sh" --no-tests=pass -E "$filter"
  step "stray followers" stray_followers --baseline
  if [ -n "$named" ]; then exit 1; fi
  echo "land-gate: passed"
  exit 0
fi

# typescript-client.yml's steps. Uses the binary the build lane already
# linked: no second `cargo build`. Chained with &&: `set -e` does not apply
# inside the `||` that step uses.
typescript() (
  LANGSPAN_BIN=$(cd "$target" && pwd)/debug/langspan &&
    test -x "$LANGSPAN_BIN" &&
    export LANGSPAN_BIN &&
    cd clients/typescript &&
    npm ci --ignore-scripts --no-audit --no-fund --silent &&
    npx --no-install tsc -p . &&
    node --test "test/*.test.ts" &&
    LANGSPAN_REQUIRE_TOOLS=1 node --test "test/package/*.test.ts"
)

# CI's full lane as CI runs it (ADR 0061): one build (portable checks +
# lint + demo), then N parallel time shards with dry runs skipped. The
# shards run the build in place from its nextest metadata: packing and
# unpacking an archive of it six times took 20 minutes (1 December 2026).
# Each shard keeps its lists in its own directory under the target;
# leftovers run once after every shard finishes.
ci_full_lane() {
  archive=$target/land-gate-tests
  rm -rf "$archive" "$target/land-gate-tests.tar.zst"
  mkdir -p "$archive"
  start_step "build"
  env LANGSPAN_CHECK_LANE=build LANGSPAN_CHECK_LINT=true \
    LANGSPAN_CHECK_PORTABLE=true LANGSPAN_CHECK_RELEASE=false \
    NEXTEST_PROFILE=default NEXTEST_RETRIES=0 \
    LANGSPAN_BENCH_DRY_RUNS=skip LANGSPAN_TEST_ARCHIVE="$archive" \
    sh "$policy_scripts/check.sh" || return $?

  mkdir -p "$target/land-gate-shards"
  k=1
  pids=
  while [ "$k" -le "$shards" ]; do
    extract=$target/land-gate-shards/$k
    mkdir -p "$extract"
    shard_fail=
    if [ -n "$failures" ]; then
      shard_fail=$extract/failures
      : >"$shard_fail"
    fi
    (
      start_step "shard $k/$shards"
      export LANGSPAN_CHECK_LANE=shard
      export LANGSPAN_TEST_ARCHIVE="$archive"
      export LANGSPAN_TEST_PARTITION="time:$k/$shards"
      export LANGSPAN_BENCH_DRY_RUNS=skip
      export LANGSPAN_TEST_EXTRACT_TO="$extract"
      export LANGSPAN_CHECK_SKIP_LEFTOVERS=true
      export LANGSPAN_TEST_THREADS="$shard_threads"
      export NEXTEST_PROFILE=default
      export NEXTEST_RETRIES=0
      # The TypeScript lane's `npm ci` runs in this tree, so the client's
      # package test runs in the shards too, where the home is read-only.
      # Absolute: npm resolves a relative cache from the client's directory.
      case $extract in
        /*) export npm_config_cache="$extract/npm-cache" ;;
        *) export npm_config_cache="$PWD/$extract/npm-cache" ;;
      esac
      if [ -n "$shard_fail" ]; then
        LANGSPAN_GATE_FAILURES=$shard_fail
        export LANGSPAN_GATE_FAILURES
      fi
      sh "$policy_scripts/check.sh"
    ) >"$target/land-gate-shards/shard-$k.log" 2>&1 &
    pids="$pids $!"
    k=$((k + 1))
  done

  # Overlap the TypeScript client with the shards: the binary is already linked.
  start_step "TypeScript client"
  typescript >"$target/land-gate-shards/typescript.log" 2>&1 &
  ts_pid=$!

  status=0
  named_only=
  # `if ! wait` would leave $? as the negation's 0, so read wait's own status.
  for pid in $pids; do
    st=0
    wait "$pid" || st=$?
    if [ "$st" = 86 ]; then
      named_only=yes
    elif [ "$st" != 0 ]; then
      status=$st
    fi
  done
  ts_st=0
  wait "$ts_pid" || ts_st=$?
  if [ "$ts_st" != 0 ]; then
    echo "land-gate: --- TypeScript client ---"
    cat "$target/land-gate-shards/typescript.log"
    if [ "$status" = 0 ]; then
      status=$ts_st
    fi
  fi

  if [ "$status" != 0 ] || [ -n "$named_only" ]; then
    k=1
    while [ "$k" -le "$shards" ]; do
      echo "land-gate: --- shard $k/$shards ---"
      cat "$target/land-gate-shards/shard-$k.log"
      k=$((k + 1))
    done
  fi
  if [ "$status" != 0 ]; then
    return "$status"
  fi
  if [ -n "$failures" ] && [ -n "$named_only" ]; then
    : >"$failures"
    k=1
    while [ "$k" -le "$shards" ]; do
      f=$target/land-gate-shards/$k/failures
      if [ -s "$f" ]; then
        cat "$f" >>"$failures"
      fi
      k=$((k + 1))
    done
    return 86
  fi

  start_step "leftover processes"
  env LANGSPAN_CHECK_LANE=leftovers sh "$policy_scripts/check.sh"
}

# Content check before any npm install (TypeScript's node_modules).
step "content check" gate_checks content --committed --blocklist "$policy_scripts/content-blocklist.txt" .

# The lander fetches the target to its private ref while it holds the push turn.
# A developer running the gate directly can use the remote-tracking branch.
frozen_decisions() (
  HEAD_SHA=$(git rev-parse HEAD) || exit 1
  target=$(python3 -I -B "$policy_scripts/land-tier1.py" --land-target) || exit 1
  target_ref=refs/langspan/land/$target
  if ! git rev-parse --verify --quiet "$target_ref" >/dev/null; then
    target_ref=refs/remotes/$target
  fi
  BASE_SHA=${LANGSPAN_GATE_BASE:-$(git merge-base "$target_ref" "$HEAD_SHA")} || exit 1
  runner_ref=$BASE_SHA
  if ! git cat-file -e "$runner_ref:scripts/frozen-decision-oracle.sh"; then
    runner_ref=6ad34918d9b34998cc4048cb89441314807294f5
  fi
  ORACLE_RUNNER=$(mktemp) || exit 1
  trap 'rm -f "$ORACLE_RUNNER"' EXIT
  git show "$runner_ref:scripts/frozen-decision-oracle.sh" > "$ORACLE_RUNNER" || exit 1
  bash "$ORACLE_RUNNER" "$BASE_SHA" "$HEAD_SHA"
)
step "frozen core decisions" frozen_decisions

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

# Cheap pull-request checks run with the build, not in front of it.
# Failures print their log and stop the gate.
mkdir -p "$target/land-gate-shards"
(
  run_step "fixed sleeps" python3 -I -B "$policy_scripts/fixed-sleeps.py" tests
  run_step "ratchets" gate_checks ratchets --check .
  run_step "workflow audit" zizmor --offline .
  run_step "workflow lint" workflow_lint
) >"$target/land-gate-shards/cheap.log" 2>&1 &
cheap_pid=$!

# CI's full lane as the merge queue runs it (ADR 0061): every setting is
# given, so one the landing inherits cannot narrow it. TypeScript overlaps
# the shards. The release build is left out, as CI does except at night.
step "followers before the tests" stray_followers --record
step "CI's check, full lane" ci_full_lane
step "stray followers" stray_followers --baseline
if ! wait "$cheap_pid"; then
  echo "land-gate: --- cheap PR checks ---"
  cat "$target/land-gate-shards/cheap.log"
  echo "land-gate: cheap PR checks failed"
  if [ -n "$failures" ]; then : >"$failures"; fi
  exit 1
fi
grep '^improved:' "$target/land-gate-shards/cheap.log" || :
if [ -n "$named" ]; then
  echo "land-gate: failed on the tests named in $failures alone"
  exit 1
fi
echo "land-gate: passed"
