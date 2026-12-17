#!/usr/bin/env sh
# The cargo targets a pull request's fast lane builds, one argument per line,
# for scripts/check.sh to pass to nextest, which builds every target it is
# given before filtering: without these it built every test binary to run 67
# of 148. It prints `--lib`, `--bins`, a `--test` for each integration test of
# langspan-core and langspan-graph, and one for each binary_id(langspan::NAME)
# in the `ci-fast` filter (.config/nextest.toml). A `--test` name applies to
# every package, so tests/briefing.rs is built, then left out by the filter.
#
# On a pull request (GITHUB_EVENT_NAME) whose HEAD^1..HEAD, the range
# scripts/ci-changes.sh reads, touches TUI_SOURCES, it adds the binaries that
# drive the live TUI and widens the filter by TUI_TESTS (--ignore-default-filter
# -E), or the merge queue is the first to run them (#1653); LAUNCH_SOURCES, the
# launch path, adds setup and tui_matrix. Not under ci-changes.sh
# (EVENT set): its setup lane adds --ignore-default-filter too, which nextest
# refuses twice. Left out: tests/live/claude_* and swarm_launch's tmux tests.
set -eu
TUI_SOURCES='^src/tui(/|\.rs$)|^src/dashboard\.rs$|^src/person/watch\.rs$'
LAUNCH_SOURCES='^src/tui/launch\.rs$|^src/cli/setup/front\.rs$'
TUI_TESTS='binary_id(langspan::daemon)&test(/semantic::live::/)|binary_id(langspan::live_terminal)|binary_id(langspan::swarm_launch)&test(/(^|::)menu::/)|binary_id(langspan::tui_matrix)'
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
bins= tests=
if printf '%s\n' "$changed" | grep -Eq "$TUI_SOURCES"; then
  bins='daemon live_terminal swarm_launch tui_matrix' tests=$TUI_TESTS
fi
if printf '%s\n' "$changed" | grep -Eq "$LAUNCH_SOURCES"; then
  [ -n "$bins" ] || bins=tui_matrix tests='binary_id(langspan::tui_matrix)'
  bins="$bins setup" tests="$tests|binary_id(langspan::setup)"
fi
[ -n "$bins" ] || exit 0
filter=$(awk '/^\[profile\.ci-fast\]$/ { on = 1; next } /^\[/ { on = 0 }
  on && grab && /^"""/ { exit } on && grab { printf "%s", $0 } on && /^default-filter = """$/ { grab = 1 }' .config/nextest.toml | tr -d ' ')
case $filter in
  *')-test('*) ;;
  *)
    echo "ci-fast-targets.sh: the ci-fast default-filter is not (...) - test(...); fix how this script adds TUI_TESTS to it" >&2
    exit 1
    ;;
esac
head=${filter%%")-test("*}
for name in $bins; do
  printf -- '--test\n%s\n' "$name"
done
printf -- '--ignore-default-filter\n-E\n%s\n' "$head|$tests${filter#"$head"}"
