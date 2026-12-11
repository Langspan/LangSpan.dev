#!/usr/bin/env bash
set -euo pipefail
sha=${1:-}
grep -Eqx '[0-9a-f]{40}' <<< "$sha" ||
  { echo "green-sha: expected a 40-character lowercase commit SHA, got: $sha" >&2; exit 2; }
: "${GH_REPO:?green-sha: GH_REPO must name the repository}"

passed() {
  gh api "repos/$GH_REPO/actions/workflows/$1/runs?event=push&branch=main&head_sha=$sha&status=success&per_page=1" \
    --jq '.total_count'
}

macos_passed() {
  ids=$(gh api "repos/$GH_REPO/actions/artifacts?name=macos-postmerge-$sha&per_page=100" \
    --jq '.artifacts[] | select(.expired == false and .workflow_run.id != null) | .workflow_run.id') || exit 1
  for id in $ids; do
    ok=$(gh api "repos/$GH_REPO/actions/runs/$id" --jq '
      .path == ".github/workflows/macos-postmerge.yml"
      and ((.head_repository.full_name // "") | ascii_downcase) == (env.GH_REPO | ascii_downcase)
      and .head_branch == "main"
      and (.event == "schedule" or .event == "workflow_dispatch")
      and .status == "completed" and .conclusion == "success"') || exit 1
    if [ "$ok" = true ]; then
      echo true
      return
    fi
  done
  echo false
}

linux=$(passed check.yml)
if [ "$linux" -eq 0 ]; then
  echo "green-sha: $sha has no green Rust checks push run on main" >&2
  echo false
  exit 0
fi
windows=$(passed windows.yml)
if [ "$windows" -eq 0 ]; then
  echo "green-sha: $sha has no green Windows push run on main" >&2
  echo false
  exit 0
fi
macos=$(macos_passed)
if [ "$macos" != true ]; then
  echo "green-sha: $sha has no green macOS post-merge run on main" >&2
  echo false
  exit 0
fi
echo true
