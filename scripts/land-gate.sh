#!/usr/bin/env sh
set -eu
policy_scripts=$(CDPATH= cd -- "$(dirname "$0")" && pwd -P)
case "${1:-}" in
  tier1) ;;
  *)
    echo "land-gate: run \`sh scripts/land-gate.sh tier1\`, or \`sh scripts/check.sh\` for the full suite" >&2
    exit 2
    ;;
esac
LANGSPAN_GATE_STARTED=$(date +%s)
LANGSPAN_GATE_CHECKS_BUILD_SECONDS=20
export LANGSPAN_GATE_STARTED LANGSPAN_GATE_CHECKS_BUILD_SECONDS
exec bash "$policy_scripts/gate-checks.sh" tier1
