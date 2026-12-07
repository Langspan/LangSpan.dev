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
# The base may approve a candidate's vector file by its exact blob; the
# harness and every other vector stay the base's.
approved=()
excluded=()
if git cat-file -e "$base:.langspan/decision-approvals.json" 2>/dev/null; then
  while IFS=$'\t' read -r path blob decision; do
    [[ $path == "$vectors"/* && $path != *..* && $blob =~ ^[0-9a-f]{40}$ &&
       $decision == https://github.com/* ]] ||
      { echo "invalid decision approval: $path $blob $decision" >&2; exit 1; }
    if [[ $(git ls-tree "$candidate" -- "$path") == "100644 blob $blob"$'\t'"$path" ]]; then
      git restore --source="$candidate" --staged --worktree -- ":(literal)$path"
      approved+=("$path")
      excluded+=(":(exclude,literal)$path")
      printf 'Using approved %s %s from %s (%s)\n' "$path" "$blob" "$candidate" "$decision"
    fi
  done < <(git show "$base:.langspan/decision-approvals.json" |
    jq -r '.approvals[] | [.path, .blob, .decision] | @tsv')
fi
unchanged() {
  git diff --exit-code "$base" -- "$harness" "$vectors" ${excluded[@]+"${excluded[@]}"}
  for path in ${approved[@]+"${approved[@]}"}; do
    git diff --exit-code "$candidate" -- ":(literal)$path"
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
