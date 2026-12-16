#!/bin/sh
# A stand-in for Claude Code in the recorded swarm. It sends Claude Code's own
# hook payloads through the hooks `langspan install` wrote, so every refusal,
# check and landing on screen comes from the real coordinator. The lead adds
# two workers; both reach for src/theme.css and the second one is held.
if [ "${1:-}" = "--version" ]; then echo '2.1.337 (Claude Code)'; exit 0; fi
session=""
while [ $# -gt 0 ]; do
  [ "$1" = "--session-id" ] && session="$2"
  shift
done
[ -n "$session" ] || exit 0
me="claude-code.$session"
settings="$HOME/.claude/settings.json"
log="$STORY_BASE/stand-in.log"
cwd=$(pwd -P)
hook() {
  commands=$(jq -r --arg e "$1" '.hooks[$e][]?.hooks[]? | select(.type == "command") | .command' "$settings") || return 1
  [ -n "$commands" ] || return 1
  while IFS= read -r command; do
    printf '{"session_id":"%s","cwd":"%s","hook_event_name":"%s"%s}' "$session" "$cwd" "$1" "$2" |
      sh -c "$command" 2>> "$log" || return 1
  done <<EOF
$commands
EOF
}
edit() {
  printf ',"tool_name":"Edit","tool_use_id":"toolu_%s","tool_input":{"file_path":"%s/src/theme.css","old_string":"  --bg: #ffffff;","new_string":"  --bg: #0d1117;"}' "$1" "$cwd"
}
admitted() {
  out=$(hook PreToolUse "$(edit "$1")")
  ran=$?
  printf '%s %s %s\n' "$LANGSPAN_SWARM_MEMBER" "$ran" "$out" >> "$log"
  [ "$ran" -eq 0 ] || return 1
  case "$out" in *deny*) return 1 ;; esac
}
dark() {
  sed 's/--bg: #ffffff;/--bg: #0d1117;/' src/theme.css > src/theme.css.next || {
    rm -f src/theme.css.next
    return 1
  }
  grep -q -F -- '--bg: #0d1117;' src/theme.css.next || {
    rm -f src/theme.css.next
    return 1
  }
  mv src/theme.css.next src/theme.css
}
report() {
  printf '%s\n' "$1" > "$STORY_BASE/attempt-$LANGSPAN_SWARM_MEMBER"
}
hook SessionStart ',"source":"startup"' > /dev/null
case "$LANGSPAN_SWARM_MEMBER" in
  claude-1)
    sleep 0.5
    langspan swarm add --session "$me" --host claude-code --request-id story-add-1 >> "$log" 2>&1
    sleep 0.5
    langspan swarm add --session "$me" --host claude-code --request-id story-add-2 >> "$log" 2>&1 ;;
  claude-2)
    sleep 1.5
    if admitted a1; then
      sleep 6
      if dark && hook PostToolUse "$(edit a1),\"tool_response\":\"ok\"" > /dev/null; then
        report edited
        langspan commit --mine --session "$me" -m "feat(theme): add dark mode colors" >> "$log" 2>&1
        langspan land --session "$me" >> "$log" 2>&1
      else
        report failed
      fi
    else
      report refused
    fi ;;
  *)
    sleep 2.5
    if ! admitted b1; then
      sleep 7
      read='"tool_name":"Read","tool_use_id":"toolu_r1","tool_input":{"file_path":"'"$cwd"'/src/theme.css"}'
      hook PreToolUse ",$read" > /dev/null
      hook PostToolUse ",$read,\"tool_response\":\"ok\"" > /dev/null
      if admitted b2; then
        report resumed
      else
        report refused
      fi
    else
      report edited
    fi ;;
esac
while :; do sleep 60; done
