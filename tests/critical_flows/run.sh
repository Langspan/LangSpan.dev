#!/usr/bin/env bash
set -euo pipefail
export LANGSPAN_REQUIRE_TOOLS=1
run_case() {
  cargo test --locked --test "$1" -- --exact "$2" |
    awk '{print} /^test result: ok\. 1 passed; 0 failed;/ {passed=1} END {exit !passed}'
}
run_case setup guide::setup_connects_after_a_yes_and_bare_langspan_says_so
run_case swarm_launch critical_flows::installed_guide_connects_first_agent_and_lands_its_commit
