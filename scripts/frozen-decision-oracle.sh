#!/usr/bin/env bash
# Run the base's decision tests against the candidate's code and locked dependencies.
set -euo pipefail

if [[ $# != 2 ]]; then
  echo "Usage: bash scripts/frozen-decision-oracle.sh BASE_SHA CANDIDATE_SHA" >&2
  exit 2
fi
repo=$(git rev-parse --show-toplevel)
base=$(git rev-parse --verify --end-of-options "$1^{commit}")
candidate=$(git rev-parse --verify --end-of-options "$2^{commit}")
scratch=$(mktemp -d)
scratch=$(cd "$scratch" && pwd -P)
tree="$scratch/candidate"
cleanup() {
  git -C "$repo" worktree remove --force "$tree" >/dev/null || true
  rm -rf "$scratch"
}
trap cleanup EXIT
git -C "$repo" -c advice.detachedHead=false worktree add --quiet --detach "$tree" "$candidate"
cd "$tree"

harness=crates/langspan-core/tests/decision_golden.rs
vectors=crates/langspan-core/tests/golden/decisions
git restore --source="$base" --staged --worktree -- "$harness" "$vectors"
# The base may approve expected results that it stores itself. An approval
# replaces one golden file, only while the base's golden and steps are the
# ones it was generated from. The harness, every steps file and every other
# vector stay the base's; nothing comes from the candidate.
approved=()
excluded=()
if git cat-file -e "$base:.langspan/decision-approvals.json" 2>/dev/null; then
  while IFS=$'\t' read -r vector artifact base_golden base_steps decisions; do
    steps=${vector%.golden}.steps.jsonl
    [[ $vector == "$vectors"/*.golden && $vector != *..* &&
       $artifact == .langspan/decision-approvals/* && $artifact != *..* &&
       $base_golden =~ ^[0-9a-f]{40}$ && $base_steps =~ ^[0-9a-f]{40}$ &&
       -n $decisions ]] ||
      { echo "invalid decision approval: $vector $artifact" >&2; exit 1; }
    for decision in $decisions; do
      [[ $decision == https://github.com/* ]] ||
        { echo "invalid decision link: $decision" >&2; exit 1; }
    done
    if [[ $(git rev-parse --verify --quiet "$base:$vector") != "$base_golden" ||
          $(git rev-parse --verify --quiet "$base:$steps") != "$base_steps" ]]; then
      printf 'Not using the approval for %s: the base has other inputs\n' "$vector"
      continue
    fi
    git show "$base:$artifact" > "$vector"
    approved+=("$vector=$artifact")
    excluded+=(":(exclude,literal)$vector")
    printf 'Using approved %s from %s:%s (%s)\n' "$vector" "$base" "$artifact" "$decisions"
  done < <(git show "$base:.langspan/decision-approvals.json" | jq -r '.approvals[] |
    [.vector, .artifact, .base_golden, .base_steps, (.decisions | join(" "))] | @tsv')
fi
unchanged() {
  git diff --exit-code "$base" -- "$harness" "$vectors" ${excluded[@]+"${excluded[@]}"}
  for entry in ${approved[@]+"${approved[@]}"}; do
    expected=$(git rev-parse "$base:${entry#*=}")
    [[ $(git hash-object --no-filters -- "${entry%%=*}") == "$expected" ]] ||
      { echo "${entry%%=*} differs from its approved expected results" >&2; exit 1; }
  done
}
unchanged
printf 'Testing core %s with the decision harness and vectors from %s\n' "$candidate" "$base"

cargo test --locked -p langspan-core --test decision_golden --no-run \
  --message-format=json-render-diagnostics > "$scratch/build.jsonl"
# A candidate manifest can point the named test target at a different source file.
binary=$(jq -ers --arg source "$tree/$harness" '
  [.[] | select(.reason == "compiler-artifact" and .profile.test and
                .target.src_path == $source and .executable != null) | .executable]
  | if length == 1 then .[0] else error("expected one binary from the base harness") end
' "$scratch/build.jsonl")
unchanged

for test in decisions_match_their_golden every_command_has_a_golden_decision; do
  # The harness names the commands added since the base instead of failing on them.
  LANGSPAN_FROZEN_DECISIONS_BASE=$base "$binary" --exact "$test" --nocapture |
    tee "$scratch/result"
  # The Rust test runner exits successfully even when a filter or ignored test runs zero cases.
  grep -Eq '^test result: ok\. 1 passed; 0 failed; 0 ignored;' "$scratch/result"
done
