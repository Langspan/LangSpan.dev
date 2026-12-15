#!/usr/bin/env bash
set -euo pipefail
: "${GH_REPO:?latest-train: GH_REPO must name the repository}"
output=${GITHUB_OUTPUT:-/dev/stdout}
summary=${GITHUB_STEP_SUMMARY:-/dev/null}

out() { printf '%s=%s\n' "$1" "$2" >> "$output"; }
stop() {
  echo "Not ready: $1" | tee -a "$summary"
  out ready false
  out reason "$1"
  exit 0
}
releasable() {
  grep -Eq '^(feat|fix|perf|deps)(\([^)]*\))?!?: ' <<< "$1"
}
breaking() {
  local log
  log=$(git log --format='%s%n%b' "$1") || exit 1
  grep -Eq '^[a-z]+(\([^)]*\))?!: |^BREAKING[ -]CHANGE: ' <<< "$log"
}

paused=$(gh issue list --state open --search 'in:title "@latest train paused"' --json number,title \
  --jq '[.[] | select(.title | startswith("@latest train paused"))] | .[0].number // empty')
[ -z "$paused" ] || stop "the kill switch is on: issue #$paused is open; close it to resume"

red=$(gh issue list --state open --label main-red --json number --jq '.[0].number // empty')
[ -z "$red" ] || stop "a main-red issue is open: #$red"

blocker=$(gh issue list --state open --label release-blocker --json number --jq '.[0].number // empty')
[ -z "$blocker" ] || stop "an open release-blocker issue blocks a release: #$blocker"

next=$(npm view langspan dist-tags.next)
latest=$(npm view langspan dist-tags.latest)
grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+-next\.[0-9]{14}\.[0-9a-f]+' <<< "$next" ||
  { echo "latest-train: npm's next is not an @next version: $next" >&2; exit 1; }
grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+' <<< "$latest" ||
  { echo "latest-train: npm's latest is not X.Y.Z: $latest" >&2; exit 1; }
soaked=$(git rev-parse --verify --quiet "refs/tags/v$next^{commit}") ||
  { echo "latest-train: no tag v$next for npm's next" >&2; exit 1; }
released=$(git rev-parse --verify --quiet "refs/tags/v$latest^{commit}") ||
  { echo "latest-train: no tag v$latest for npm's latest" >&2; exit 1; }
out soaked "$soaked"
out next "$next"
out latest "$latest"
echo "@next $next is $soaked; @latest $latest is $released." | tee -a "$summary"

git merge-base --is-ancestor "$released" "$soaked" ||
  stop "@next $next is not ahead of @latest $latest"
count=0
while IFS= read -r subject; do
  if releasable "$subject"; then count=$((count + 1)); fi
done < <(git log --format=%s "$released..$soaked")
[ "$count" -gt 0 ] || stop "@next $next holds no feat, fix, perf or deps commit since @latest $latest"
! breaking "$released..$soaked" ||
  stop "a breaking change is in $released..$soaked; the owner releases a major or minor bump by hand"

unsoaked=()
for workflow in dst-nightly.yml fuzz.yml load.yml; do
  runs=$(gh api "repos/$GH_REPO/actions/workflows/$workflow/runs?head_sha=$soaked&status=success&per_page=100" \
    --jq '[.workflow_runs[] | select(.event == "schedule" or .event == "workflow_dispatch")] | length')
  [ "$runs" -gt 0 ] || unsoaked+=("$workflow")
done
if [ "${#unsoaked[@]}" -gt 0 ]; then
  out unsoaked "${unsoaked[*]}"
  stop "@next $soaked has not soaked in ${unsoaked[*]}: no green scheduled or dispatched run on that commit"
fi
[ "$(bash scripts/green-sha.sh "$soaked")" = true ] ||
  stop "@next $soaked lacks green Rust checks, Windows or macOS post-merge"

base=$(git rev-parse HEAD)
policy=$(git show "$soaked:.langspan/promotion.json")
workflow=$(jq -er '.workflow | strings' <<< "$policy")
paths=()
while IFS= read -r path; do paths+=("$path"); done < <(jq -er '.hosted_policy[]' <<< "$policy")
changed=$(git --literal-pathspecs diff --name-only "$soaked" "$base" -- \
  .langspan/promotion.json ".github/workflows/$workflow" "${paths[@]}")
[ -z "$changed" ] || stop "hosted policy changed after @next $soaked: $(tr '\n' ' ' <<< "$changed")"

out ready true
out reason "promote @next $next ($soaked) with $count releasable commit(s)"
echo "Ready: promote @next $next at $soaked." | tee -a "$summary"
