#!/usr/bin/env bash
# Decides what a CI run's change touches, and writes `code`, `one_way` and `dry_runs`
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
# Environment: EVENT (github.event_name), BEFORE (github.event.before),
# BASE_SHA and HEAD_SHA (the merge group's), GITHUB_OUTPUT.
#
# A failed git command stops the script (set -e) instead of reading as
# "nothing changed".
set -eu

echo "critical_flows=tests/critical_flows/run.sh" >> "$GITHUB_OUTPUT"
if [ "${1:-}" = --critical-only ]; then exit 0; fi

here=$(cd "$(dirname "$0")" && pwd)
one_way=false
policy_available=true
if [ "$EVENT" = pull_request ]; then
  one_way=$(python3 -I - <<'PY'
import json, subprocess, sys
try:
    policy = subprocess.check_output(["git", "show", "HEAD^1:.langspan/promotion.json"])
    paths = json.loads(policy)["hosted_policy"]
    if not isinstance(paths, list) or not all(isinstance(p, str) and p and "\0" not in p for p in paths):
        raise ValueError("invalid hosted_policy paths")
except (subprocess.CalledProcessError, ValueError, KeyError, TypeError):
    print("unknown")
    sys.exit(0)
one_way = [
    *paths, ".github", ".langspan", "SECURITY.md", "src/security",
    "crates/langspan-core/src/authority.rs", "src/daemon/websocket",
    "crates/langspan-windows/src/acl.rs", "crates/langspan-windows/src/token.rs",
    "crates/langspan-windows/src/owner_only.rs", "src/swarm/codex_sandbox.rs",
    "src/install/settings.rs", "src/fs/settings_file.rs",
]
diff = subprocess.run(["git", "--literal-pathspecs", "diff", "--quiet", "--no-renames",
                       "HEAD^1", "HEAD", "--", *one_way])
if diff.returncode not in (0, 1):
    sys.exit(diff.returncode)
print("true" if diff.returncode else "false")
PY
  )
  if [ "$one_way" = unknown ]; then
    one_way=true
    policy_available=false
  fi
fi
echo "one_way=$one_way" >> "$GITHUB_OUTPUT"

if [ "${1:-}" = --lane-only ]; then
  fast=true
  if [ "$one_way" = true ]; then
    fast=false
    if [ "$policy_available" = true ] &&
       [[ ${REVERT_BRANCH:-} =~ ^(land/revert-|revert/)([0-9a-f]{8})(-r[0-9]+)?$ ]] &&
       target=$(git rev-parse --verify "${BASH_REMATCH[2]}^{commit}") &&
       [ "$(git rev-list --count 'HEAD^1..HEAD^2')" = 1 ] &&
       [ "$(git show -s --format=%P HEAD^2)" = "$(git rev-parse HEAD^2^1)" ] &&
       git rev-list --first-parent HEAD^2^1 | grep -Fx "$target" >/dev/null &&
       expected=$(git merge-tree --write-tree --merge-base="$target" HEAD^2^1 "$target^1") &&
       [ "$expected" = "$(git rev-parse 'HEAD^2^{tree}')" ] &&
       merged=$(git merge-tree --write-tree --merge-base="$target" HEAD^1 "$target^1") &&
       [ "$merged" = "$(git rev-parse 'HEAD^{tree}')" ]; then
      fast=true
    fi
  fi
  echo "fast=$fast" >> "$GITHUB_OUTPUT"
  exit 0
fi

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

code=true
dry_runs=run
from=
to=HEAD
selection_event=$EVENT
if [ "$EVENT" = land ]; then
  # Both new (all-zero before) and updated candidates cover the entire branch.
  from=$(git merge-base origin/main HEAD)
  selection_event=pull_request
elif [ "$EVENT" = pull_request ]; then
  from=HEAD^1
elif [ "$EVENT" = merge_group ] && [ -n "$BASE_SHA" ] && [ -n "$HEAD_SHA" ]; then
  from=$BASE_SHA
  to=$HEAD_SHA
elif [ "$EVENT" = push ] && [ "$(git rev-parse HEAD^1)" = "$BEFORE" ]; then
  from=HEAD^1
fi
if [ -n "$from" ]; then
  changed=$(git diff --no-renames --name-only "$from" "$to")
  if [ "$selection_event" = pull_request ] && [ -n "$changed" ] && ! printf '%s\n' "$changed" | grep -Ev '\.md$' | grep -q . \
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

select_mode=full
select_targets=
select_filter=
select_reason="full: conservative fallback to full suite"
if [ -n "$from" ]; then
  if sel_out=$(bash "$here/gate-checks.sh" ci-shards select --event "$selection_event" --root . --format github --paths-file - <<< "$changed"); then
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
if [ "$selection_event" = pull_request ] && [ -n "${changed:-}" ] && printf '%s\n' "$changed" | grep -Eq "$SETUP_SOURCES"; then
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

changed_binaries=
if [ "$selection_event" = pull_request ]; then
  while IFS= read -r path; do
    case "$path" in
      tests/* | crates/*/tests/*) [ -f "$path" ] || continue ;;
      *) continue ;;
    esac
    id=
    if [[ $path =~ ^tests/live/([a-zA-Z0-9_-]+)\.rs$ ]]; then
      if grep -Fxq "path = \"$path\"" Cargo.toml; then id=langspan::${BASH_REMATCH[1]}; fi
    elif [[ $path =~ ^(crates/([a-zA-Z0-9_-]+)/)?tests/([a-zA-Z0-9_-]+)(\.rs$|/) ]]; then
      prefix=${BASH_REMATCH[1]}
      package=${BASH_REMATCH[2]:-langspan}
      name=${BASH_REMATCH[3]}
      if [ -f "${prefix}tests/$name.rs" ] || [ -f "${prefix}tests/$name/main.rs" ]; then
        id=$package::$name
      fi
    fi
    if [ -z "$id" ]; then
      printf -- '- Unmapped changed test file: `%s`\n' "$path" >> "${GITHUB_STEP_SUMMARY:-/dev/stderr}"
      continue
    fi
    case " $changed_binaries " in
      *" $id "*) ;;
      *) changed_binaries="${changed_binaries:+$changed_binaries }$id" ;;
    esac
  done <<< "${changed:-}"
  if [ -n "$changed_binaries" ]; then code=true; fi
fi

echo "changed_binaries=$changed_binaries" >> "$GITHUB_OUTPUT"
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
