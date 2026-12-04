#!/bin/sh
# Captures bare `langspan` in a real terminal (tmux, 100x30) against
# temporary homes. Usage: sh capture.sh LANGSPAN_BINARY OUTPUT_DIR
set -eu
bin=$1
out=$2
base=$(mktemp -d /tmp/ls-front-door.XXXXXX)
sock=ls-front-door-$$
daemon=
trap 'tmux -L "$sock" kill-server 2>/dev/null || true; [ -z "$daemon" ] || kill "$daemon"; rm -rf "$base"' EXIT
mkdir -p "$out"

# A pane running `langspan ARGS` with HOME and the state directory under $1.
start() {
	home=$1
	shift
	tmux -L "$sock" kill-server 2>/dev/null || true
	tmux -L "$sock" -f /dev/null new-session -d -x 100 -y 30 -c "$base" \
		env -i HOME="$home" PATH=/usr/bin:/bin TERM=xterm-256color LANG=en_US.UTF-8 \
		COLORTERM=truecolor "$@" "$bin" --home "$home"
}
wait_for() {
	i=0
	until tmux -L "$sock" capture-pane -p | grep -q "$1"; do
		i=$((i + 1))
		[ "$i" -lt 300 ] || { echo "timed out waiting for $1" >&2; tmux -L "$sock" capture-pane -p >&2; exit 1; }
		sleep 0.1
	done
}
capture() {
	tmux -L "$sock" capture-pane -p -e >"$out/$1.ansi"
	tmux -L "$sock" capture-pane -p >"$out/$1.txt"
}

# 1. A home where `langspan install` wrote Claude Code's settings: the interface.
setup=$base/set-up
mkdir -p "$setup/.claude"
echo '{}' >"$setup/.claude.json"
"$bin" install --hosts claude-code --apply --home "$setup" >"$out/1-install.txt" 2>&1
start "$setup"
wait_for 'Nothing needs you\|coordinator unavailable'
sleep 1
capture 1-set-up-home-opens-the-interface
tmux -L "$sock" send-keys q

# 2. The same home with motion off.
start "$setup" LANGSPAN_NO_ANIMATION=1
wait_for 'Nothing needs you\|coordinator unavailable'
sleep 1
capture 2-set-up-home-no-animation
tmux -L "$sock" send-keys q

# 3. A fresh home: the guide, then the interface.
fresh=$base/fresh
mkdir -p "$fresh/.claude"
echo '{}' >"$fresh/.claude.json"
start "$fresh" LANGSPAN_AUTOSTART=off
wait_for 'Choose agents'
sleep 1
capture 3a-fresh-home-guide-choose-agents
tmux -L "$sock" send-keys Enter
wait_for 'Review changes'
sleep 0.5
capture 3b-fresh-home-guide-review
tmux -L "$sock" send-keys Enter
wait_for 'Nothing needs you\|coordinator unavailable'
sleep 1
capture 3c-fresh-home-lands-in-the-interface
tmux -L "$sock" send-keys q

# 4. The set-up home with its coordinator running: the header says the data
# is up to date.
"$bin" daemon --state-dir "$setup/.local/state/langspan" >/dev/null 2>&1 &
daemon=$!
start "$setup" LANGSPAN_NO_ANIMATION=1
wait_for 'up to date'
sleep 1
capture 4-set-up-home-with-a-coordinator
tmux -L "$sock" send-keys q
