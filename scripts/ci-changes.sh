#!/usr/bin/env bash
# Decides what a CI run's change touches, and writes `code` and `dry_runs`
# to $GITHUB_OUTPUT. Each job runs it for itself, so the Linux and macOS
# jobs start together. check.yml reads `code`; bench.yml reads `dry_runs`.
#
# A pull request that changes only Markdown builds
# nothing, except the Markdown in KNOWLEDGE_PATHS: the agent instructions,
# the engineering knowledge and the skills, which tests read
# (tests/engineering_knowledge.rs, tests/readme_and_agent_docs.rs). Other files under docs/
# count as code, since a test replays a recorded host session kept in
# docs/evidence/. The jobs still run and pass, so a required check is never
# left waiting, as it would be with a workflow-level paths filter. Pushes to
# main, manual runs and the nightly run always check.
#
# The benchmark harness's dry runs (tests/benchmark_harness.rs) took about
# 11 minutes of macOS's 18 (issue #286), so they run in bench.yml, outside
# the merge queue, and only when the change
# touches a path in BENCH_PATHS: the harness, the briefing, hook and daemon
# code it drives, and what builds or runs the suite. The core, daemon,
# hook, briefing and text entries name directories, so code moved into a
# new module there still runs them (issue #341); briefing and text receive
# the briefing render and redaction code that leave hook. A pull request is
# HEAD^1..HEAD. A merge-queue commit is its group's base..head, so the pull
# requests queued ahead count too. A push to main is HEAD^1..HEAD when it
# adds one commit (a squash merge), and otherwise runs them. Manual and
# nightly runs always run them. Every merge group runs the full code lane.
#
# A pull request that touches the TUI (src/tui.rs, anything under src/tui/,
# src/dashboard.rs or src/person/watch.rs) keeps the ci-fast lane and also
# builds and runs the tests that drive the live TUI. langspan::daemon runs
# only its semantic::live module: tests/daemon/semantic_live.rs spawns
# `langspan live` on a pty and reads the screen (the map check that #1653
# missed). langspan::live_terminal is entirely that. langspan::swarm_launch
# runs only its menu test, the one case there that does. langspan::tui_matrix
# snapshots the TUI screen in-process, including the map. Every other pull
# request keeps the ci-fast profile in .config/nextest.toml. Left out, because
# they do not spawn langspan and read its TUI screen: tui_fuzz (in-process
# copy checks, no binary), install_script (the installer stub), tmux (the
# pane helper), capture_swarm_host and the ignored claude_* binaries (a real
# host CLI).
#
# Environment: EVENT (github.event_name), BEFORE (github.event.before),
# BASE_SHA and HEAD_SHA (the merge group's), GITHUB_OUTPUT.
#
# A failed git command stops the script (set -e) instead of reading as
# "nothing changed".
set -eu

BENCH_PATHS='^benchmarks/
|^tests/benchmark_harness\.rs$
|^src/(daemon|hook|briefing|text)(/|\.rs$)
|^src/claude_code\.rs$
|^crates/langspan-core/src/
|^(Cargo\.toml|Cargo\.lock|rust-toolchain\.toml)$
|^\.config/nextest\.toml$
|^\.github/workflows/(check|bench)\.yml$
|^scripts/(check|test-foreign-home|ci-changes)\.sh$'

KNOWLEDGE_PATHS='^(AGENTS|CLAUDE)\.md$|^docs/engineering(-standard)?\.md$|^docs/engineering/|^\.agents/skills/'

SETUP_SOURCES='^src/cli/task_skills\.rs$|^src/cli/task_skills/|^src/skill\.md$|^src/cli/skill\.rs$|^src/cli/setup/plan\.rs$'

TUI_SOURCES='^src/tui\.rs$|^src/tui/|^src/dashboard\.rs$|^src/person/watch\.rs$'

code=true
dry_runs=run
from=
to=HEAD
if [ "$EVENT" = pull_request ]; then
  from=HEAD^1
elif [ "$EVENT" = merge_group ] && [ -n "$BASE_SHA" ] && [ -n "$HEAD_SHA" ]; then
  from=$BASE_SHA
  to=$HEAD_SHA
elif [ "$EVENT" = push ] && [ "$(git rev-parse HEAD^1)" = "$BEFORE" ]; then
  from=HEAD^1
fi
if [ -n "$from" ]; then
  changed=$(git diff --no-renames --name-only "$from" "$to")
  if [ "$EVENT" = pull_request ] && [ -n "$changed" ] && ! printf '%s\n' "$changed" | grep -Ev '\.md$' | grep -q . \
      && ! printf '%s\n' "$changed" | grep -Eq "$KNOWLEDGE_PATHS" \
      && ! printf '%s\n' "$changed" | grep -Eq "$SETUP_SOURCES"; then
    code=false
  fi
  pattern=$(printf '%s' "$BENCH_PATHS" | tr -d '\n ')
  # grep exits 1 for no match; anything else (a bad pattern) stops the
  # script rather than skip the dry runs.
  matches=$(grep -Ec -- "$pattern" <<< "$changed") || [ $? -eq 1 ]
  if [ -n "$changed" ] && [ "$matches" -eq 0 ]; then
    dry_runs=skip
  fi
fi

here=$(cd "$(dirname "$0")" && pwd)
select_mode=full
select_targets=
select_filter=
select_reason="full: conservative fallback to full suite"
if [ -n "$from" ]; then
  if sel_out=$(bash "$here/gate-checks.sh" ci-shards select --event "$EVENT" --root . --format github --paths-file - <<< "$changed"); then
    while IFS='=' read -r k v; do
      case "$k" in
        select_mode) select_mode=$v ;;
        select_targets) select_targets=$v ;;
        select_filter) select_filter=$v ;;
        select_reason) select_reason=$v ;;
      esac
    done <<< "$sel_out"
  else
    select_mode=full
    select_targets=
    select_filter=
    select_reason="full: selector exited non-zero; conservative fallback to full suite"
  fi
else
  if sel_out=$(bash "$here/gate-checks.sh" ci-shards select --event "$EVENT" --root . --format github); then
    while IFS='=' read -r k v; do
      case "$k" in
        select_mode) select_mode=$v ;;
        select_targets) select_targets=$v ;;
        select_filter) select_filter=$v ;;
        select_reason) select_reason=$v ;;
      esac
    done <<< "$sel_out"
  fi
fi
if [ "$select_mode" != selected ] && [ "$select_mode" != full ]; then
  select_mode=full
  select_targets=
  select_filter=
  select_reason="full: unrecognized selector mode; conservative fallback to full suite"
fi
ci_fast_default_filter() {
  awk '
    /^\[profile\.ci-fast\]$/ { in_profile = 1; next }
    /^\[/ { in_profile = 0 }
    in_profile && /default-filter *= *"""/ { grab = 1; next }
    grab && /^"""/ { exit }
    grab { printf "%s ", $0 }
  ' "$here/../.config/nextest.toml"
}

# $1 starts with " | " and is inserted before the profile's ") - test(" exclusion.
insert_before_slow_exclusion() {
  fragment=$1
  filter=$2
  needle=') - test('
  case "$filter" in
    *"$needle"*) ;;
    *)
      echo "ci-changes.sh: the ci-fast filter has no slow-test exclusion to extend" >&2
      exit 1
      ;;
  esac
  prefix=${filter%%"$needle"*}
  suffix=${filter#*"$needle"}
  printf '%s' "${prefix}${fragment}${needle}${suffix}"
}

if [ "$EVENT" = pull_request ] && [ -n "${changed:-}" ] && printf '%s\n' "$changed" | grep -Eq "$SETUP_SOURCES"; then
  fast_list=$(cd "$here/.." && sh "$here/ci-fast-targets.sh")
  select_targets=$(printf '%s\n--test\nsetup' "$fast_list" | tr '\n' ' ')
  raw=$(awk '
    /^\[profile\.ci-fast\]$/ { in_profile = 1; next }
    /^\[/ { in_profile = 0 }
    in_profile && /default-filter *= *"""/ { grab = 1; next }
    grab && /^"""/ { exit }
    grab { printf "%s ", $0 }
  ' "$here/../.config/nextest.toml")
  select_filter=$(printf '%s' "$raw" | sed 's/)[[:space:]]*-[[:space:]]*test(/ | binary_id(langspan::setup)) - test(/')
  case "$select_filter" in
    *'binary_id(langspan::setup)'*) ;;
    *)
      echo "ci-changes.sh: could not add langspan::setup to the ci-fast filter" >&2
      exit 1
      ;;
  esac
  select_mode=selected
  select_reason="selected ci-fast plus langspan::setup: the diff touches a setup skill source"
fi
if [ "$EVENT" = pull_request ] && [ -n "${changed:-}" ] && printf '%s\n' "$changed" | grep -Eq "$TUI_SOURCES"; then
  tui_fragment=' | binary_id(langspan::daemon) & test(/semantic::live::/) | binary_id(langspan::live_terminal) | binary_id(langspan::swarm_launch) & test(/(^|::)menu::/) | binary_id(langspan::tui_matrix)'
  case "$select_filter" in
    *'binary_id(langspan::setup)'*)
      select_filter=$(insert_before_slow_exclusion "$tui_fragment" "$select_filter")
      select_reason="selected ci-fast plus langspan::setup and the live TUI tests: the diff touches a setup skill source and the TUI"
      ;;
    *)
      fast_list=$(cd "$here/.." && sh "$here/ci-fast-targets.sh")
      select_targets=$(printf '%s\n' "$fast_list" | tr '\n' ' ')
      select_filter=$(insert_before_slow_exclusion "$tui_fragment" "$(ci_fast_default_filter)")
      select_mode=selected
      select_reason="selected ci-fast plus the live TUI tests: the diff touches the TUI"
      ;;
  esac
  for name in daemon live_terminal swarm_launch tui_matrix; do
    select_targets="$select_targets --test $name"
  done
  case "$select_filter" in
    *'binary_id(langspan::daemon)'*'test(/semantic::live::/)'*'binary_id(langspan::live_terminal)'*'binary_id(langspan::swarm_launch)'*'test(/(^|::)menu::/)'*'binary_id(langspan::tui_matrix)'*) ;;
    *)
      echo "ci-changes.sh: could not add the live TUI tests to the ci-fast filter" >&2
      exit 1
      ;;
  esac
fi

echo "code=$code" >> "$GITHUB_OUTPUT"
echo "dry_runs=$dry_runs" >> "$GITHUB_OUTPUT"
echo "select_mode=$select_mode" >> "$GITHUB_OUTPUT"
echo "select_targets=$select_targets" >> "$GITHUB_OUTPUT"
echo "select_filter=$select_filter" >> "$GITHUB_OUTPUT"
echo "select_reason=$select_reason" >> "$GITHUB_OUTPUT"
echo "touches code: $code"
echo "benchmark dry runs: $dry_runs"
echo "test selection: $select_mode ($select_reason)"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Test selection"
    echo "- Event: \`$EVENT\`"
    echo "- Mode: \`$select_mode\`"
    echo "- Reason: $select_reason"
    if [ "$select_mode" = selected ] && [ -n "$select_targets" ]; then
      echo "- Cargo targets: \`$select_targets\`"
    fi
  } >> "$GITHUB_STEP_SUMMARY"
fi
