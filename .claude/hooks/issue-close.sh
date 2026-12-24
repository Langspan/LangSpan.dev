set -u
exec 2>/dev/null
decided=0
out=
timer=

deny() {
  printf '%s' "{\"hookSpecificOutput\": {\"hookEventName\": \"PreToolUse\", \"permissionDecision\": \"deny\", \"permissionDecisionReason\": \"issue-close guard: $1 This command may close an issue, so it is denied until the guard runs; build it with \`bash scripts/gate-checks.sh --binary\` and try again.\"}}"
}

finish() {
  if [ -n "$out" ]; then rm -f "$out"; fi
  if [ -n "$timer" ]; then kill -KILL -- "-$timer" || kill -KILL "$timer"; fi
  if [ "$decided" = 0 ]; then
    decided=1
    deny "the guard stopped before it decided."
  fi
  exit 0
}
trap finish EXIT
trap 'exit 0' TERM INT HUP

refuse() {
  decided=1
  deny "$1"
  exit 0
}

allow() {
  decided=1
  exit 0
}

input=$(cat) || refuse "could not read the hook input."
root=${CLAUDE_PROJECT_DIR:-.}
if [ -f "$root/scripts/content-blocklist.txt" ]; then
  LANGSPAN_CONTENT_BLOCKLIST="$root/scripts/content-blocklist.txt"
  export LANGSPAN_CONTENT_BLOCKLIST
fi
limit=${ISSUE_CLOSE_HOOK_WAIT_S:-25}
edge='(^|[^A-Za-z0-9_]|\\[nrtbf])'
tail='([^A-Za-z0-9_]|$)'

seen() {
  printf '%s' "$input" | LC_ALL=C grep -q "$@"
  case $? in
    0) return 0 ;;
    1) return 1 ;;
    *) refuse "could not read the command (grep failed)." ;;
  esac
}

if ! seen '[^ -~[:space:]]' && ! seen -F -e '\u' -e '\\\n'; then
  seen -iE "${edge}gh${tail}" || allow
  seen -iE "close|${edge}api${tail}|${edge}comment${tail}|${edge}review${tail}|${edge}create${tail}|${edge}edit${tail}|${edge}new${tail}|${edge}merge${tail}|body-file|--body" || allow
fi

out=$(mktemp "${TMPDIR:-/tmp}/issue-close.XXXXXX") || refuse "no temporary file for the guard's answer."
woke=0
trap 'woke=1' USR1
set -m
bash "$root/scripts/gate-checks.sh" issue-close >"$out" <<EOF &
$input
EOF
job=$!
(
  sleep "$limit"
  kill -USR1 $$
) >/dev/null &
timer=$!
wait "$job"
status=$?
if [ "$woke" = 1 ] && kill -0 "$job"; then
  refuse "gate-checks did not answer within ${limit} seconds (it may still be building)."
fi
if [ "$woke" = 1 ]; then
  wait "$job"
  status=$?
fi
if [ "$status" != 0 ]; then
  refuse "gate-checks failed (exit $status)."
fi
answer=$(cat "$out" && printf x) || refuse "could not read gate-checks' answer."
decided=1
printf '%s' "${answer%x}"
