#!/usr/bin/env sh
# The landing gate: what `langspan land COMMIT...` runs on exactly the result
# before it pushes (.langspan/land.json, ADR 0054): `gate-checks tier1`, the
# checks that end within a minute. The full suite is scripts/check.sh, which
# CI runs on main after the push.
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
