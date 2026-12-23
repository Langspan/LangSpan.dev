#!/usr/bin/env sh
# The cargo targets a pull request's fast lane builds, one argument per line,
# for scripts/check.sh to pass to nextest, which builds every target it is
# given before filtering: without these it built every test binary to run 67
# of 148. It prints `--lib`, `--bins`, a `--test` for each integration test of
# langspan-core and langspan-graph, and one for each binary_id(langspan::NAME)
# in the `ci-fast` filter (.config/nextest.toml). A `--test` name applies to
# every package, so tests/briefing.rs is built, then left out by the filter.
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
