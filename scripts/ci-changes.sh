#!/usr/bin/env bash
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
    "crates/langspan-core/src/authority.rs",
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

KNOWLEDGE_PATHS='^(AGENTS|CLAUDE)\.md$|^docs/engineering(-standard)?\.md$|^docs/engineering/|^\.agents/skills/'

SETUP_SOURCES='^src/cli/task_skills\.rs$|^src/cli/task_skills/|^src/skill\.md$|^src/cli/skill\.rs$|^src/cli/setup/plan\.rs$'

code=true
from=
selection_event=$EVENT
if [ "$EVENT" = land ]; then
  from=$(git merge-base origin/main HEAD)
  selection_event=pull_request
elif [ "$EVENT" = pull_request ]; then
  from=HEAD^1
elif [ "$EVENT" = push ] && [ "$(git rev-parse HEAD^1)" = "$BEFORE" ]; then
  from=HEAD^1
fi
if [ -n "$from" ]; then
  changed=$(git diff --no-renames --name-only "$from" HEAD)
  if [ "$selection_event" = pull_request ] && [ -n "$changed" ] && ! printf '%s\n' "$changed" | grep -Ev '\.md$' | grep -q . \
      && ! printf '%s\n' "$changed" | grep -Eq "$KNOWLEDGE_PATHS" \
      && ! printf '%s\n' "$changed" | grep -Eq "$SETUP_SOURCES"; then
    code=false
  fi
fi

changed_binaries=
if [ "$selection_event" = pull_request ]; then
  if printf '%s\n' "${changed:-}" | grep -Eq "$SETUP_SOURCES"; then
    changed_binaries=langspan::setup
  fi
  while IFS= read -r path; do
    case "$path" in
      tests/* | crates/*/tests/*) [ -f "$path" ] || continue ;;
      *) continue ;;
    esac
    id=
    if [[ $path =~ ^(crates/([a-zA-Z0-9_-]+)/)?tests/([a-zA-Z0-9_-]+)(\.rs$|/) ]]; then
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
echo "touches code: $code"
echo "changed test binaries: ${changed_binaries:-none}"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  printf '### Test selection\n- Event: `%s`\n- Changed test binaries: `%s`\n' "$EVENT" "${changed_binaries:-none}" >> "$GITHUB_STEP_SUMMARY"
fi
