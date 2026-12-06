#!/bin/sh
# Captures Ember in a real terminal: tmux on a private server, the real
# binary, a fresh home and state directory. Usage: capture.sh LANGSPAN OUT
set -eu
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
out=$2
mkdir -p "$out"
home=$(mktemp -d)
git init -q "$home/repository"
sock=ember-evidence-$$
t() { tmux -L "$sock" "$@"; }
trap 't kill-server 2>/dev/null || true; rm -rf "$home"' EXIT

wait_for() {
	tries=0
	until t capture-pane -p -t "$1" | grep -Fq "$2"; do
		tries=$((tries + 1))
		[ "$tries" -lt 150 ] || { echo "Missing '$2' in pane $1" >&2; return 1; }
		sleep 0.1
	done
}

shot() {
	name=$1 width=$2 height=$3 env=$4
	shift 4
	case $1 in
		live) ready='coordinator is not reachable' ;;
		setup) ready='Choose agents' ;;
	esac
	t kill-server 2>/dev/null || true
	t -f /dev/null new-session -d -x "$width" -y "$height" -c "$home/repository" \
		env -i PATH=/usr/bin:/bin HOME="$home" LC_ALL=en_US.UTF-8 LANGSPAN_AUTOSTART=off $env "$bin" "$@"
	wait_for 0.0 "$ready"
	ansi=$(t capture-pane -p -e)
	plain_text=$(t capture-pane -p)
	printf '%s\n' "$ansi" >"$out/$name.ansi"
	printf '%s\n' "$plain_text" >"$out/$name.txt"
	t send-keys q
	sleep 0.5
	t kill-server 2>/dev/null || true
}

frames() { # NAME WIDTH HEIGHT ENV COMMAND SECONDS: every distinct frame
	name=$1 width=$2 height=$3 env=$4 command=$5 seconds=$6
	t kill-server 2>/dev/null || true
	t -f /dev/null new-session -d -x "$width" -y "$height" \
		"env -i PATH=/usr/bin:/bin HOME=$home LC_ALL=en_US.UTF-8 $env $bin $command; sleep 5"
	i=0 n=0 last=
	while [ "$i" -lt $((seconds * 25)) ]; do
		frame=$(t capture-pane -p -e)
		if [ "$frame" != "$last" ]; then
			n=$((n + 1))
			printf '%s\n' "$frame" >"$out/$name.frame$n.ansi"
			last=$frame
		fi
		i=$((i + 1))
		sleep 0.04
	done
	echo "$name: $n distinct frames in ${seconds}s" >>"$out/frames.txt"
	t send-keys q
	t kill-server 2>/dev/null || true
}

colour='TERM=xterm-256color COLORTERM=truecolor'
still="$colour LANGSPAN_NO_ANIMATION=1"
plain='TERM=xterm-256color NO_COLOR=1'
state="--state-dir $home/state"
# No coordinator runs for this state directory, so the interface stays on
# its home screen. A coordinator on a fresh home lists the agents not yet
# set up, and the overview replaces the home.

for size in '100 30' '40 30'; do
	set -- $size
	shot "home-$1x$2-colour" "$1" "$2" "$colour" live --state-dir "$home/state"
	shot "home-$1x$2-still" "$1" "$2" "$still" live --state-dir "$home/state"
	shot "home-$1x$2-no-color" "$1" "$2" "$plain" live --state-dir "$home/state"
	shot "home-$1x$2-no-color-still" "$1" "$2" "$plain LANGSPAN_NO_ANIMATION=1" live --state-dir "$home/state"
	shot "setup-$1x$2-colour" "$1" "$2" "$colour" setup --interactive --home "$home"
	shot "setup-$1x$2-still" "$1" "$2" "$still" setup --interactive --home "$home"
	shot "setup-$1x$2-no-color" "$1" "$2" "$plain" setup --interactive --home "$home"
	shot "setup-$1x$2-no-color-still" "$1" "$2" "$plain LANGSPAN_NO_ANIMATION=1" setup --interactive --home "$home"
done
shot setup-58x24-short 58 24 "$plain" setup --interactive --home "$home"
shot setup-40x30-dumb 40 30 'TERM=dumb NO_COLOR=1' setup --interactive --home "$home"
# Ember beside a real Claude Code session and its own mascot, at 160 x 30.
# Claude Code runs with the real home, so it is signed in; nothing is typed.
t kill-server 2>/dev/null || true
t -f /dev/null new-session -d -x 160 -y 30 -c "$PWD" "claude"
t split-window -h -t 0 env -i PATH=/usr/bin:/bin HOME="$home" LC_ALL=en_US.UTF-8 $colour "$bin" live --state-dir "$home/state"
wait_for 0.0 'Claude Code v'
wait_for 0.1 'Resting'
t capture-pane -p -e -t 0.0 >"$out/beside-claude-code.left.ansi"
t capture-pane -p -e -t 0.1 >"$out/beside-claude-code.right.ansi"
t capture-pane -p -t 0.0 >"$out/beside-claude-code.left.txt"
t capture-pane -p -t 0.1 >"$out/beside-claude-code.right.txt"
t kill-server 2>/dev/null || true

: >"$out/frames.txt"
frames home-motion "100" "30" "$colour" "live $state" 12
frames home-motion-still "100" "30" "$still" "live $state" 12
