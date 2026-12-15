set -u
exec 2>/dev/null
decided=0
out=
timer=
sleeper=
fifo=

deny() {
  printf '%s' "{\"hookSpecificOutput\": {\"hookEventName\": \"PreToolUse\", \"permissionDecision\": \"deny\", \"permissionDecisionReason\": \"issue-close guard: $1 This command may close an issue, so it is denied until the guard runs; build it with \`bash scripts/gate-checks.sh --binary\` and try again.\"}}"
}

stop_timer() {
  if [ -n "$sleeper" ]; then
    kill "$sleeper" 2>/dev/null || true
    sleeper=
  fi
  if [ -n "$timer" ]; then
    kill "$timer" 2>/dev/null || true
    timer=
  fi
}

finish() {
  stop_timer
  if [ -n "$fifo" ]; then rm -f "$fifo"; fi
  if [ "$decided" = 0 ]; then
    decided=1
    deny "the guard stopped before it decided."
  fi
  if [ -n "$out" ]; then rm -f "$out"; fi
  exit 0
}
trap finish EXIT
trap 'exit 0' TERM INT HUP

refuse() {
  if [ "$decided" != 0 ]; then
    exit 0
  fi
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
  seen -iE "close|${edge}api${tail}|${edge}comment${tail}|${edge}review${tail}|${edge}create${tail}|${edge}edit${tail}|body-file|--body" || allow
fi

out=$(mktemp "${TMPDIR:-/tmp}/issue-close.XXXXXX") || refuse "no temporary file for the guard's answer."
woke=0
trap 'woke=1' USR1
set -m
bash "$root/scripts/gate-checks.sh" issue-close >"$out" <<EOF &
$input
EOF
job=$!
parent=$$
fifo=$(mktemp -u "${TMPDIR:-/tmp}/issue-close-sleep.XXXXXX")
mkfifo "$fifo" || refuse "no timer pipe for the guard."
bash -c '
  sleep "$1" &
  printf "%s\n" "$!" > "$2"
  wait "$!"
  if [ "$?" -eq 0 ]; then
    kill -USR1 "$3" 2>/dev/null || true
  fi
' bash "$limit" "$fifo" "$parent" >/dev/null &
timer=$!
sleeper=$(cat "$fifo" 2>/dev/null || true)
rm -f "$fifo"
fifo=
wait "$job"
status=$?
if [ "$woke" = 1 ] && kill -0 "$job"; then
  stop_timer
  refuse "gate-checks did not answer within ${limit} seconds (it may still be building)."
fi
if [ "$woke" = 1 ]; then
  wait "$job"
  status=$?
fi
if [ "$status" != 0 ]; then
  stop_timer
  refuse "gate-checks failed (exit $status)."
fi
answer=$(cat "$out" && printf x) || {
  stop_timer
  refuse "could not read gate-checks' answer."
}
stop_timer
decided=1
printf '%s' "${answer%x}"
