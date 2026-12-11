#!/bin/sh
set -eu
scripts=$(CDPATH= cd -- "$(dirname "$0")" && pwd -P)
unset LANGSPAN_GATE_ONLY LANGSPAN_GATE_FAILURES LANGSPAN_TEST_STAGE LANGSPAN_TEST_SHARD
unset LANGSPAN_TEST_ARCHIVE LANGSPAN_CHECK_LANE LANGSPAN_CHECK_SKIP_LEFTOVERS
export LANGSPAN_REQUIRE_TOOLS=1 LANGSPAN_GATE_SHARDS=6
target=${LANGSPAN_GATE_TARGET_DIR:-${CARGO_TARGET_DIR:-target}}
mkdir -p "$target/land-gate-shards"
for shard in 1 2 3 4 5 6; do
  : > "$target/land-gate-shards/shard-$shard.log"
done
sh "$scripts/land-gate.sh"
for shard in 1 2 3 4 5 6; do
  bash "$scripts/gate-checks.sh" test-integrity counts "$target/land-gate-shards/shard-$shard.log" --summaries 1
done
