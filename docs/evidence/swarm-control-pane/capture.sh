#!/bin/sh
# Capture the swarm's control pane with a member waiting on a permission
# prompt. Usage: capture.sh LANGSPAN_BINARY OUT_DIR
#
# A real coordinator, a fresh home and state directory, a temporary Git
# repository, and a fake `claude` that replays Claude Code 2.1.336's
# recorded SessionStart and PermissionRequest payloads through the real
# hook commands. `langspan swarm start` opens the private tmux server; the
# control pane is the real `langspan swarm view`.
set -eu
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
mkdir -p "$2"
out=$(cd "$2" && pwd)
fixtures=$(cd "$(dirname "$0")/../../../fixtures/claude-code-2.1.336-swarm" && pwd)
base=$(mktemp -d /tmp/lsp-control.XXXXXX)
home=$base/home state=$base/state root=$base/work
mkdir -p "$home" "$base/bin" "$base/t" "$root"
export HOME="$home" TMUX_TMPDIR="$base/t" LANGSPAN_AUTOSTART=off
export PATH="$base/bin:$(dirname "$(command -v tmux)"):/usr/bin:/bin"
unset TMUX TMUX_PANE
trap '"$bin" --state-dir "$state" daemon stop >/dev/null 2>&1 || true; kill "$daemon" 2>/dev/null || true; rm -rf "$base"' EXIT

git -C "$root" init --quiet -b main
echo demo >"$root/README.md"
git -C "$root" add . && git -C "$root" -c user.name=demo -c user.email=demo@example.invalid commit --quiet -m init
"$bin" daemon --state-dir "$state" >/dev/null 2>&1 &
daemon=$!
echo '{}' >"$home/.claude.json"
"$bin" --state-dir "$state" install --hosts claude-code --apply --home "$home" >/dev/null
python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["hooks"]["SessionStart"][0]["hooks"][0]["command"])' \
	"$home/.claude/settings.json" >"$base/session-start.cmd"
for name in session-start permission-request-bash; do
	sed "s#/work/demo#$root#g" "$fixtures/$name.json" |
		python3 -c 'import json,sys; b=json.load(sys.stdin); b["session_id"]="@SESSION@"; print(json.dumps(b))' >"$base/$name.json"
done
cat >"$base/bin/claude" <<EOF
#!/bin/sh
# A stand-in for claude: it replays recorded hook payloads, nothing more.
while [ \$# -gt 0 ]; do
  case "\$1" in
    --session-id) session="\$2"; shift ;;
    --settings) settings="\$2"; shift ;;
  esac
  shift
done
send() { sed "s/@SESSION@/\$session/" "$base/\$1.json" | sh -c "\$2" >>"$base/hooks.log" 2>&1; }
send session-start "\$(cat "$base/session-start.cmd")"
echo "fake claude \$session: type 'permission' to replay a permission prompt"
while read -r line; do
  [ "\$line" = permission ] && send permission-request-bash "\$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["hooks"]["PermissionRequest"][0]["hooks"][0]["command"])' "\$settings")"
done
EOF
chmod 755 "$base/bin/claude"

cd "$root"
"$bin" --state-dir "$state" swarm start --lead claude-code --with claude-code,claude-code --json >"$base/launched.json"
python3 -c 'import json,sys; j=json.load(open(sys.argv[1])); print(j["socket"], j["window_id"], j["control_pane"], " ".join(m["pane_id"] for m in j["members"]))' \
	"$base/launched.json" >"$base/ids"
read -r socket window control lead second third <"$base/ids"
t() { tmux -L "$socket" "$@"; }
t resize-window -t "$window" -x 120 -y 40
sleep 6
t send-keys -t "$third" permission Enter
sleep 6

shot() {
	t capture-pane -p -e -t "$control" >"$out/$1.ansi"
	t capture-pane -p -t "$control" >"$out/$1.txt"
}
shot control-pane-120x40-waiting
{
	echo "window title (#{@langspan_title}): $(t display-message -p -t "$window" '#{@langspan_title}')"
	echo "window name (#{window_name}): $(t display-message -p -t "$window" '#{window_name}')"
	echo "panes: control $control, claude-1 $lead, claude-2 $second, claude-3 $third"
	echo "active pane before w: $(t display-message -p -t "$window" '#{pane_id}')"
	t select-pane -t "$control"
	echo "active pane after selecting the control pane: $(t display-message -p -t "$window" '#{pane_id}')"
	t send-keys -t "$control" w
	sleep 2
	echo "active pane after w: $(t display-message -p -t "$window" '#{pane_id}')"
} >"$out/focus-and-title.txt"
t capture-pane -p -t "$window" -S 0 >/dev/null
t kill-server 2>/dev/null || true
