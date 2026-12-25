#!/usr/bin/env bash
# One issue per platform while main is red; Tier 1 of the landing gate stops
# landings while it is open.
#
# Usage: main-red.sh report   the platform's result on a main commit
#        main-red.sh guard    an issue was closed: reopen an incident that
#                             names nothing that now prevents it
# The workflows pass their values in the environment.
set -euo pipefail

evidence='`Prevented-by: <test path, check or PR>`'
marker='<!-- main-red-followup -->'
by_workflow_or_member='(.user.login == "github-actions[bot]" or (.author_association | IN("OWNER", "MEMBER")))'

need() {
  if [[ ! ${!1-} =~ ^($2)$ ]]; then
    echo "main-red: $1='${!1-}' is not valid; the workflow sets it" >&2
    exit 1
  fi
}

say() {
  printf '%s\n' "$1" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
}

# Prints: prevented told main-red main-red-followup by_workflow_or_member, each true or false.
facts() {
  local at=repos/$REPO/issues/$1
  { gh api "$at" --jq . && gh api --paginate "$at/comments?per_page=100" --jq '.[]'; } | jq -rs '
    .[0].body //= "" | [.[] | select('"$by_workflow_or_member"').body] as $texts | [.[0].labels[].name] as $labels
    | [any($texts[] | split("\n")[]; test("^Prevented-by: [^[:space:]]")),
       any($texts[]; contains("<!-- main-red-followup -->")),
       any($labels[]; . == "main-red"),
       any($labels[]; . == "main-red-followup"),
       (.[0] | '"$by_workflow_or_member"')]
    | map(tostring) | join(" ")'
}

label() {
  if [ "$1" = main-red ]; then
    set -- "$1" B60205 "A check is failing on main"
  else
    set -- "$1" FBCA04 "Main is green and prevention is pending"
  fi
  gh label create "$1" --repo "$REPO" --force --color "$2" --description "$3"
}

# relabel NUMBER ADD HAS_ADD REMOVE HAS_REMOVE
relabel() {
  if [ "$3" = false ]; then
    label "$2"
    gh issue edit "$1" --repo "$REPO" --add-label "$2"
  fi
  if [ "$5" = true ]; then
    gh issue edit "$1" --repo "$REPO" --remove-label "$4"
  fi
}

plain() {
  LC_ALL=C tr -cd '\n -~' | tr -d '`' | cut -c1-300
}

red_report() {
  local jobs tests green since
  jobs=$(gh api "repos/$REPO/actions/runs/$RUN_ID/jobs?per_page=100" --jq '
    .jobs[] | select(.conclusion | IN("failure", "cancelled", "timed_out"))
    | "- \(.name): \(.conclusion) \(.html_url)"' | plain) || jobs=
  tests=$(printf '%s' "${FAILED-}" | plain | sed -n '1,51s/..*/- `&`/p')
  since="$SERVER_URL/$REPO/commits/$SHA"
  if [ "$PLATFORM" = Linux ]; then
    green=$(gh run list --repo "$REPO" --workflow check.yml --event push --branch main \
      --status success --limit 1 --json headSha --jq '.[0].headSha // ""') || green=
    if [[ $green =~ ^[0-9a-f]{40}$ ]]; then since="$SERVER_URL/$REPO/compare/$green...$SHA"; fi
  fi
  cat <<REPORT
The $PLATFORM checks ended with $RESULT on main at [\`${SHA:0:7}\`]($SERVER_URL/$REPO/commit/$SHA).

Run: $url

### Failing jobs

${jobs:-The failing jobs could not be listed; the run shows them.}

### Failed tests

${tests:-No failed test was recorded: the job failed outside the tests, or stopped before their report.}

### What came in

$since

Nothing is reverted automatically. While this issue has the \`main-red\` label, \`langspan land\` refuses every landing on main but an exact \`git revert\` of the breaking commit with a \`Fixes-main-red: #N\` line naming this issue. When $PLATFORM is green again, landing resumes. Closing the incident requires a $evidence line.
REPORT
}

report() {
  need PLATFORM 'Linux|macOS'
  need RESULT '[a-z_]*'
  need RUN_ID '[0-9]+'
  need SHA '[0-9a-f]{40}'
  need REPO '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+'
  need SERVER_URL 'https://[A-Za-z0-9.-]+'
  case $RESULT in
    success | failure | cancelled) ;;
    *) say "The $PLATFORM check ended with '$RESULT': nothing to report."; return ;;
  esac
  local title url number known body told=false prevented=false red=false followup=false
  title="main-red: $PLATFORM checks failing on main"
  url=$SERVER_URL/$REPO/actions/runs/$RUN_ID
  number=$(gh api --paginate "repos/$REPO/issues?state=open&per_page=100" \
    --jq ".[] | select(.pull_request == null and .title == \"$title\" and $by_workflow_or_member).number" | sort -n | sed -n 1p)
  if [ -n "$number" ]; then
    known=$(facts "$number")
    read -r prevented told red followup _ <<<"$known"
  fi
  if [ "$RESULT" != success ]; then
    body=$(red_report)
    if [ -z "$number" ]; then
      label main-red
      url=$(gh issue create --repo "$REPO" --title "$title" --label main-red --body-file - <<<"$body")
      say "Opened $url"
    else
      relabel "$number" main-red "$red" main-red-followup "$followup"
      gh issue comment "$number" --repo "$REPO" --body-file - <<<"$body"
      say "Commented on #$number."
    fi
  elif [ -z "$number" ]; then
    say "$PLATFORM is green and no main-red issue is open."
  elif [ "$prevented" = true ]; then
    gh issue close "$number" --repo "$REPO" \
      --comment "$PLATFORM is green on main again at $SHA: $url. Closing."
    say "Closed #$number."
  else
    relabel "$number" main-red-followup "$followup" main-red "$red"
    if [ "$told" = false ]; then
      gh issue comment "$number" --repo "$REPO" --body "Main is green again. This issue stays open until a member adds a $evidence line naming what now stops this class of failure. Closing it without that line reopens it. $marker"
    fi
    say "Main is green. #$number remains open for prevention."
  fi
}

guard() {
  need ISSUE_NUMBER '[1-9][0-9]*'
  need ISSUE_TITLE '.+'
  need REPO '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+'
  local labeled known
  labeled=$(jq -r 'any(.[]; . == "main-red" or . == "main-red-followup")' <<<"$ISSUE_LABELS")
  case $ISSUE_TITLE in "main-red:"* | "@latest paused"*) ;; *) [ "$labeled" = true ] || return 0 ;; esac
  known=$(facts "$ISSUE_NUMBER")
  if [[ $known == "false "* && ($labeled == true || $known == *" true") ]]; then
    gh issue reopen "$ISSUE_NUMBER" --repo "$REPO" --comment "Reopened because this incident has no recorded prevention. A member has to add a $evidence line to the body or a comment before closing."
  fi
}

case "${1-}" in
  report | guard) "$1" ;;
  *) echo "usage: main-red.sh report | guard" >&2; exit 2 ;;
esac
