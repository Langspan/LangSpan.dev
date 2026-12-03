#!/bin/sh
# Replay one unread handoff and one writable control on a disposable coordinator.
set -eu
umask 077
bin=$1
case "$bin" in /*) ;; *) exit 2 ;; esac
trial=$(mktemp -d "${2:?supply a short disposable directory}/hof.XXXXXX")
state=$trial/state
work=$trial/work
mkdir "$state" "$work" "$trial/home"
echo "$trial"
clean() { env -i PATH=/usr/bin:/bin HOME="$trial/home" LANGSPAN_AUTOSTART=off "$@"; }
cli() { clean "$bin" --state-dir "$state" "$@"; }
env -i PATH=/usr/bin:/bin HOME="$trial/home" LANGSPAN_AUTOSTART=off "$bin" --state-dir "$state" daemon >"$trial/daemon.log" 2>&1 &
pid=$!
cleanup() {
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 2' HUP INT TERM
attempt=0
until cli status --json >"$trial/ready.json" 2>"$trial/startup.err"; do
    kill -0 "$pid" && [ "$attempt" -lt 100 ] || exit 2
    attempt=$((attempt + 1))
    sleep 0.1
done
cli workspace add trial "$work" --request-id workspace --json >"$trial/workspace.json"
cli session start sender trial --request-id sender --json >"$trial/sender.json"
event() {
    jq -nc --arg cwd "$work" --arg session "$1" --arg event "$2" --arg turn "$3" \
        '{session_id:$session,cwd:$cwd,hook_event_name:$event,turn_id:$turn,prompt:"continue",source:"startup",transcript_path:"/dev/null"}'
}
hook() { clean "$bin" hook codex --state-dir "$state" --workspace trial --root "$work" --budget-ms 4000; }
for who in alpha beta; do
    event "$who" SessionStart start | hook >"$trial/$who.start" 2>"$trial/$who.start.log"
done
cli handoff sender "unread handoff marker" --request-id lost --json >"$trial/lost.sent"
cli messages status trial lost --json >"$trial/before.json"
event alpha UserPromptSubmit first >"$trial/first.input"
closed=0
hook <"$trial/first.input" 1</dev/null 2>"$trial/first.log" || closed=$?
cli messages status trial lost --json >"$trial/after.json"
cli events --limit 1000 --json >"$trial/after-failed-events.json"
for who in beta alpha; do
    event "$who" UserPromptSubmit retry | hook >"$trial/$who.retry" 2>"$trial/$who.retry.log"
done
cli messages status trial lost --json >"$trial/retry.json"
cli handoff sender "writable control marker" --request-id control --json >"$trial/control.sent"
for who in beta alpha; do
    event "$who" UserPromptSubmit control | hook >"$trial/$who.control" 2>"$trial/$who.control.log"
done
cli messages status trial control --json >"$trial/control.json"
cli events --limit 1000 --json >"$trial/events.json"
shown() {
    if grep -Fq "$1" "$2"; then echo true; else echo false; fi
}
jq -n --argjson closed "$closed" --slurpfile before "$trial/before.json" \
    --slurpfile after "$trial/after.json" --slurpfile retry "$trial/retry.json" \
    --slurpfile control "$trial/control.json" --slurpfile events "$trial/events.json" \
    --argjson a "$(shown "unread handoff marker" "$trial/alpha.retry")" \
    --argjson b "$(shown "unread handoff marker" "$trial/beta.retry")" \
    --argjson ac "$(shown "writable control marker" "$trial/alpha.control")" \
    --argjson bc "$(shown "writable control marker" "$trial/beta.control")" \
    'def acks($id): [$events[0].outcome.events[].event |
        select(.type=="message_acknowledged" and .message_id==$id) | .session_id];
     {closed_exit:$closed,before:$before[0].outcome.status.state,after:$after[0].outcome.status.state,
      retry:{alpha:$a,beta:$b,state:$retry[0].outcome.status.state,acks:acks("lost")},
      control:{alpha:$ac,beta:$bc,state:$control[0].outcome.status.state,acks:acks("control")}}' >"$trial/observed.json"
cat "$trial/observed.json"
jq -e '.before=="pending" and .control=={alpha:false,beta:true,state:"done",acks:["codex.beta"]}' "$trial/observed.json" >/dev/null
jq -e '.after=="pending" and .retry.state=="done" and (.retry.alpha != .retry.beta) and
       .retry.acks==[if .retry.alpha then "codex.alpha" else "codex.beta" end]' "$trial/observed.json" >/dev/null
