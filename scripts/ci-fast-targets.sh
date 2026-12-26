#!/usr/bin/env sh
set -eu
printf '%s\n' --lib --bins
for file in crates/langspan-core/tests/*.rs crates/langspan-graph/tests/*.rs; do
  name=${file##*/}
  printf -- '--test\n%s\n' "${name%.rs}"
done
names=$(awk '/^\[profile\.ci-fast\]$/ { on = 1; next } /^\[/ { on = 0 } on' .config/nextest.toml |
  grep -o 'binary_id(langspan::[a-z0-9_]*)' | sed 's/^binary_id(langspan::\(.*\))$/\1/')
if [ -z "$names" ]; then
  echo "ci-fast-targets.sh: the ci-fast profile in .config/nextest.toml names no binary_id(langspan::NAME); run from the repository root, or fix this script if the filter changed form" >&2
  exit 1
fi
for name in $names; do
  printf -- '--test\n%s\n' "$name"
done
[ "${GITHUB_EVENT_NAME:-}" = pull_request ] && [ -z "${EVENT:-}" ] || exit 0
changed=$(git diff --no-renames --name-only HEAD^1 HEAD)
printf '%s\n' "$changed" | grep -q '^src/cli/setup/overview\.rs$' || exit 0
filter=$(awk '/^\[profile\.ci-fast\]$/ { on = 1; next } /^\[/ { on = 0 }
  on && grab && /^"""/ { exit } on && grab { printf "%s", $0 } on && /^default-filter = """$/ { grab = 1 }' .config/nextest.toml | tr -d ' ')
case $filter in
  *')-test('*) ;;
  *)
    echo "ci-fast-targets.sh: the ci-fast default-filter is not (...) - test(...); fix how this script widens it" >&2
    exit 1
    ;;
esac
head=${filter%%")-test("*}
printf -- '--test\nsetup\n--ignore-default-filter\n-E\n%s\n' "$head|binary_id(langspan::setup)${filter#"$head"}"
