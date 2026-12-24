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
set -eu
policy_scripts=$(CDPATH= cd -- "$(dirname "$0")" && pwd -P)
export LANGSPAN_GATE_POLICY="${policy_scripts%/*}"
if [ -n "${LANGSPAN_GATE_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$LANGSPAN_GATE_TARGET_DIR
  export CARGO_TARGET_DIR
fi
case "${1:-}" in
  tier1)
    LANGSPAN_GATE_STARTED=$(date +%s)
    LANGSPAN_GATE_CHECKS_BUILD_SECONDS=20
    export LANGSPAN_GATE_STARTED LANGSPAN_GATE_CHECKS_BUILD_SECONDS
    exec bash "$policy_scripts/gate-checks.sh" tier1 ;;
  '') ;;
  *) echo "land-gate: unknown mode $1" >&2; exit 2 ;;
esac
target=${CARGO_TARGET_DIR:-target}
# Same shard count as check.yml's full lane (slice:K/6).
shards=${LANGSPAN_GATE_SHARDS:-6}
# Cap each shard so six of them do not oversubscribe a laptop. CI's macOS
# shard jobs use 3 test threads each.
shard_threads=${LANGSPAN_GATE_TEST_THREADS:-3}
LANGSPAN_TEST_SCRATCH_ROOT=$(mktemp -d /tmp/lXXX) || exit 1
export LANGSPAN_TEST_SCRATCH_ROOT
trap 'rm -rf "$LANGSPAN_TEST_SCRATCH_ROOT"' EXIT
gate_checks() {
  bash "$policy_scripts/gate-checks.sh" "$@"
}

exec 3>&1
start_step() {
  run_step "$@" || exit $?
}

# CI's full lane as CI runs it (ADR 0061): one build (portable checks +
# lint + demo), then N parallel shards. The
# shards run the build in place from its nextest metadata: packing and
# unpacking an archive of it six times took 20 minutes (1 December 2026).
# Leftovers run once after every shard finishes.
ci_full_lane() {
  archive=$target/land-gate-tests
  rm -rf "$archive" "$target/land-gate-tests.tar.zst"
  mkdir -p "$archive"
  start_step "build"
  env LANGSPAN_CHECK_LANE=build LANGSPAN_CHECK_LINT=true \
    LANGSPAN_CHECK_PORTABLE=true LANGSPAN_CHECK_RELEASE=false \
    NEXTEST_PROFILE=default NEXTEST_RETRIES=0 \
    LANGSPAN_TEST_ARCHIVE="$archive" \
    sh "$policy_scripts/check.sh" || return $?

  mkdir -p "$target/land-gate-shards"
  k=1
  pids=
  while [ "$k" -le "$shards" ]; do
    shard_dir=$target/land-gate-shards/$k
    mkdir -p "$shard_dir"
    (
      start_step "shard $k/$shards"
      export LANGSPAN_CHECK_LANE=shard
      export LANGSPAN_TEST_ARCHIVE="$archive"
      export LANGSPAN_TEST_PARTITION="slice:$k/$shards"
      export LANGSPAN_CHECK_SKIP_LEFTOVERS=true
      export LANGSPAN_TEST_THREADS="$shard_threads"
      export NEXTEST_PROFILE=default
      export NEXTEST_RETRIES=0
      sh "$policy_scripts/check.sh"
    ) >"$target/land-gate-shards/shard-$k.log" 2>&1 &
    pids="$pids $!"
    k=$((k + 1))
  done

  status=0
  # `if ! wait` would leave $? as the negation's 0, so read wait's own status.
  for pid in $pids; do
    wait "$pid" || status=$?
  done

  if [ "$status" != 0 ]; then
    k=1
    while [ "$k" -le "$shards" ]; do
      echo "land-gate: --- shard $k/$shards ---"
      cat "$target/land-gate-shards/shard-$k.log"
      k=$((k + 1))
    done
    return "$status"
  fi

  start_step "leftover processes"
  env LANGSPAN_CHECK_LANE=leftovers sh "$policy_scripts/check.sh"
}

step "content check" gate_checks content --committed --blocklist "$policy_scripts/content-blocklist.txt" .

# The lander fetches the target to its private ref.
# A developer running the gate directly can use the remote-tracking branch.
frozen_decisions() (
  HEAD_SHA=$(git rev-parse HEAD) || exit 1
  target=$(gate_checks land-target) || exit 1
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
# read as a YAML tag). actionlint checks the workflows' syntax and
# expressions; shellcheck's advice is left to review.
workflow_lint() (
  actionlint -shellcheck= .github/workflows/*.yml
)

# Cheap pull-request checks run with the build, not in front of it.
# Failures print their log and stop the gate.
mkdir -p "$target/land-gate-shards"
(
  run_step "ratchets" gate_checks ratchets --check .
  run_step "workflow audit" zizmor --offline .
  run_step "workflow lint" workflow_lint
) >"$target/land-gate-shards/cheap.log" 2>&1 &
cheap_pid=$!

# CI's full lane as a push to main runs it (ADR 0061): every setting is
# given, so one the landing inherits cannot narrow it.
# The release build is left out, as CI does except at night.
step "CI's check, full lane" ci_full_lane
if ! wait "$cheap_pid"; then
  echo "land-gate: --- cheap PR checks ---"
  cat "$target/land-gate-shards/cheap.log"
  echo "land-gate: cheap PR checks failed"
  exit 1
fi
grep '^improved:' "$target/land-gate-shards/cheap.log" || :
echo "land-gate: passed"
