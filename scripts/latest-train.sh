#!/usr/bin/env bash
# Decides whether the daily @latest train may promote the soaked @next
# (issue #1458, Stage 3). Run from a full clone of main with its tags. It
# reads npm's dist-tags and GitHub, changes nothing, and writes its verdict as
# key=value lines to $GITHUB_OUTPUT (or stdout): ready=true|false, reason,
# and when ready the release pull request, its head and the soaked commit.
# A gate that is not met prints ready=false and its reason and exits 0; a
# read that fails exits 1, so the train never promotes on a guess.
set -euo pipefail
: "${GH_REPO:?latest-train: GH_REPO must name the repository}"
RELEASE_BRANCH=${RELEASE_BRANCH:-release-please--branches--main--components--langspan}
output=${GITHUB_OUTPUT:-/dev/stdout}

out() { printf '%s=%s\n' "$1" "$2" >> "$output"; }
stop() {
  echo "Not ready: $1"
  out ready false
  out reason "$1"
  exit 0
}
releasable() {
  grep -Eq '^(feat|fix|perf|deps)(\([^)]*\))?!?: ' <<< "$1"
}
# grep reads the whole log from a here-string: piped, grep -q's early exit
# would kill git log with SIGPIPE and pipefail would hide the match.
breaking() {
  local log
  # Called under `!`, where set -e is off: a failed read must still fail.
  log=$(git log --format='%s%n%b' "$1") || exit 1
  grep -Eq '^[a-z]+(\([^)]*\))?!: |^BREAKING[ -]CHANGE: ' <<< "$log"
}

paused=$(gh issue list --state open --search 'in:title "@latest train paused"' --json number,title \
  --jq '[.[] | select(.title | startswith("@latest train paused"))] | .[0].number // empty')
[ -z "$paused" ] || stop "the kill switch is on: issue #$paused is open; close it to resume"

# gate-checks labels a main-red issue main-red, and next.yml reads that label.
red=$(gh issue list --state open --label main-red --json number --jq '.[0].number // empty')
[ -z "$red" ] || stop "a main-red issue is open: #$red"

# A priority alone never blocks: P0 and P1 also mark roadmap and setup work.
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
echo "@next $next is $soaked; @latest $latest is $released."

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

pr=$(gh pr list --state open --head "$RELEASE_BRANCH" --base main --json number,headRefOid \
  --jq 'if length == 1 then "\(.[0].number) \(.[0].headRefOid)" else empty end')
[ -n "$pr" ] || stop "there is not exactly one open release pull request from $RELEASE_BRANCH"
read -r number head <<< "$pr"
base=$(gh api "repos/$GH_REPO/commits/$head" --jq '.parents[0].sha')
git cat-file -e "$base^{commit}" ||
  { echo "latest-train: the release pull request's base $base is not in this clone" >&2; exit 1; }
git merge-base --is-ancestor "$soaked" "$base" ||
  stop "the release pull request is based on $base, which does not contain @next $soaked"
while IFS= read -r subject; do
  ! releasable "$subject" ||
    stop "main has a releasable commit after @next that has not soaked: $subject"
done < <(git log --format=%s "$soaked..$base")
! breaking "$soaked..$base" || stop "a breaking change landed after @next $soaked"
policy=$(git show "$soaked:.langspan/promotion.json")
workflow=$(jq -er '.workflow | strings' <<< "$policy")
paths=()
while IFS= read -r path; do paths+=("$path"); done < <(jq -er '.hosted_policy[]' <<< "$policy")
changed=$(git --literal-pathspecs diff --name-only "$soaked" "$base" -- \
  .langspan/promotion.json ".github/workflows/$workflow" "${paths[@]}")
[ -z "$changed" ] || stop "hosted policy changed after @next $soaked: $(tr '\n' ' ' <<< "$changed")"

out ready true
out pr "$number"
out head "$head"
out reason "release pull request #$number promotes @next $next ($soaked) with $count releasable commit(s)"
echo "Ready: release pull request #$number at $head promotes @next $next."
