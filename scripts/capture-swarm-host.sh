#!/usr/bin/env bash
set -euo pipefail
umask 077

prepare_hooks() {
    local vendor=$1 config=$2 work=$3 out=$4 repo=$5 id=$6
    langspan hooks install "$vendor" --workspace "capture-$id" --root "$repo" --apply >/dev/null
    cat > "$work/record.py" <<'PY'
import contextlib, fcntl, json, os, sys, time
from pathlib import Path

directory = Path(sys.argv[1])
try:
    event = json.load(sys.stdin.buffer)
    if 'user_email' in event:
        event['user_email'] = None
    payload = json.dumps(event, ensure_ascii=False).replace(str(Path.home()), '~')
    with (directory / 'hooks.jsonl').open('a') as hooks:
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            try:
                fcntl.flock(hooks, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                time.sleep(max(0, min(0.05, deadline - time.monotonic())))
        else:
            raise TimeoutError("capture log lock")
        hooks.write(payload + '\n')
        hooks.flush()
        with (directory / 'hook-env-names.jsonl').open('a') as names:
            names.write(json.dumps(sorted(os.environ)) + '\n')
except Exception:
    with contextlib.suppress(OSError):
        (directory / 'recording-error.txt').touch()
    print('Could not record hook. Capture is incomplete.', file=sys.stderr)
PY
    python3 -I -B - "$config" "$work/record.py" "$out" "$vendor" <<'PY'
import json, shlex, sys
from pathlib import Path

config, recorder, out, vendor = sys.argv[1:]
path = Path(config)
settings = json.loads(path.read_text())
command = shlex.join([sys.executable, '-I', '-B', recorder, out])
events = settings['hooks' if vendor == 'cursor' else 'langspan']
if not events:
    sys.exit('No installed hook commands.')
for entries in events.values():
    original, = entries
    if 'hooks' in original:
        entries = original['hooks']
        original, = entries
    if original['type'] != 'command' or not original['command']:
        sys.exit('Unrecognized project hook.')
    entries.append({**original, 'command': command})
path.write_text(json.dumps(settings, indent=2, ensure_ascii=False) + '\n')
PY
    touch "$out/hooks.jsonl" "$out/hook-env-names.jsonl"
}

[[ ${BASH_SOURCE[0]} == "$0" ]] || return 0

die() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# -ge 1 && $# -le 2 ]] || die "Usage: $0 {cursor|agy} [new-output-directory]"
case $1 in
    cursor) program=cursor-agent; vendor=cursor; config=.cursor/hooks.json ;;
    agy) program=agy; vendor=antigravity; config=.agents/hooks.json ;;
    *) die "Choose cursor or agy." ;;
esac
[[ -t 0 && -t 1 ]] || die "Run this from an interactive terminal."
echo "Create a temporary Git workspace and private tmux server. Install project hooks."
if [[ $vendor == cursor ]]; then
    echo "Launch cursor-agent --new-session-id UUID once."
else
    echo "Launch agy once with no ID, then once with --conversation UUID."
fi
echo "Use your signed-in account. Submit one fixed prompt in each accepted session."
echo "Save hook payloads, environment names, screens and exit statuses for review."
printf 'Type YES to start: '
IFS= read -r consent && [[ $consent == YES ]] || die "Capture canceled."

bin=$(type -P "$program") || die "Missing $program on PATH."
bin=$(cd -- "$(dirname -- "$bin")" && pwd -P)/$(basename -- "$bin")
for tool in python3 uuidgen tmux langspan git; do
    command -v "$tool" >/dev/null || die "Missing $tool on PATH."
done
id=$(uuidgen | LC_ALL=C tr '[:upper:]' '[:lower:]')
[[ $id =~ ^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$ ]] || die "Expected UUIDv4."
out=${2:-capture-$1-$id}
mkdir -- "$out" || die "Choose a new output directory with an existing parent."
out=$(cd -- "$out" && pwd -P)
printf '%s\n' "$id" > "$out/supplied-id.txt"
work=$(mktemp -d /tmp/lscap.XXXXXXXX)
server=lscap-$id
export TMUX_TMPDIR="$work" TMPDIR="$work" LANGSPAN_STATE_DIR="$work/state" LANGSPAN_AUTOSTART=off
unset TMUX TMUX_PANE LANGSPAN_CAPTURE_DIR
mux() { tmux -f /dev/null -L "$server" "$@"; }
daemon_pid=
cleanup() {
    mux kill-server 2>/dev/null || :
    if [[ -n $daemon_pid ]]; then
        kill "$daemon_pid" 2>/dev/null || :
        wait "$daemon_pid" 2>/dev/null || :
    fi
    rm -rf -- "$work"
    printf 'OUTDIR: %s\nReview OUTDIR before committing any of it.\n' "${out/#"$HOME"/\~}"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

repo="$work/repo"
git init --quiet --template= "$repo"
cd "$repo"
python3 -I -B - "$bin" "$out" "$program" <<'PY'
import re, subprocess, sys
from pathlib import Path

binary, directory, program = sys.argv[1:]
path = Path(binary).resolve(strict=True)
pattern = r'\d{4}\.\d{2}\.\d{2}-[0-9a-f]+' if program == 'cursor-agent' else r'\d+\.\d+\.\d+'
version = next((m.group() for p in reversed(path.parts)
                if (m := re.fullmatch(f'({pattern})(?:,[0-9]+)?', p))), None)
if not version:
    reported = subprocess.check_output([binary, '--version'], text=True, timeout=15)
    version = re.search(pattern, reported)
    if not version:
        sys.exit('Could not identify host build from install path or --version.')
    version = version.group()
home = str(Path.home())
(Path(directory) / 'host.txt').write_text(
    f'{binary}\n{path}\n{version}\n'.replace(home, '~'))
PY
langspan daemon > /dev/null 2>&1 &
daemon_pid=$!
for ((i=0; i<50; i++)); do
    if langspan status --json >/dev/null 2>&1; then break; fi
    sleep 0.1
done
langspan status --json >/dev/null || die "Private coordinator unavailable."
prepare_hooks "$vendor" "$config" "$work" "$out" "$repo" "$id"
cat > "$work/pane.sh" <<'SH'
#!/usr/bin/env bash
status_file=$1
shift
"$@"
status=$?
printf '%s\n' "$status" > "$status_file"
printf '\nHost exited (%s). Press Ctrl-b, release, then d to save the screen.\n' "$status"
while IFS= read -r _; do :; done
SH

screen() {
    mux capture-pane -p -J -S - -t cap |
        python3 -I -B -c 'import os, sys; sys.stdout.write(sys.stdin.read().replace(os.path.expanduser("~"), "~"))'
}
count() { wc -l < "$out/hooks.jsonl" | tr -d ' '; }
attach() { mux attach-session -t cap; }
run_capture() {
    local label=$1 start before end status
    shift
    start=$(count)
    status="$work/$label.status"
    echo "At the input box, BEFORE typing a prompt, press Ctrl-b, release, then d."
    echo "If the host exits, use the same keys at the exit message."
    printf 'Press Enter to open %s. ' "$label"
    IFS= read -r _
    mux new-session -d -s cap -c "$repo" -e "LANGSPAN_SWARM=capture-$id" \
        -e "LANGSPAN_SWARM_MEMBER=$vendor-1" -- bash "$work/pane.sh" "$status" "$@"
    attach
    before=$(count)
    screen > "$out/$label-start-screen.txt"
    if [[ ! -s $status ]]; then
        echo 'Submit exactly: Reply with the word ready.'
        echo 'After the reply (or an error), press Ctrl-b, release, then d.'
        printf 'Press Enter to return to the host. '
        IFS= read -r _
        attach
        for ((i=0; i<15; i++)); do
            if [[ -s $status ]] || (( $(count) > start )); then break; fi
            sleep 1
        done
        screen > "$out/$label-prompt-screen.txt"
        while [[ ! -s $status ]]; do
            echo "Use the host's normal quit action, then Ctrl-b, release, then d at the exit message."
            printf 'Press Enter to return to the host. '
            IFS= read -r _
            attach
        done
    fi
    screen > "$out/$label-exit-screen.txt"
    cp "$status" "$out/$label-exit-status.txt"
    mux kill-session -t cap
    end=$(count)
    [[ ! -e $out/recording-error.txt ]] || die "Hook recording failed."
    python3 -I -B - "$out" "$vendor" "$label" "$start" "$before" "$end" <<'PY'
import json, sys
from pathlib import Path

directory, vendor, label, start, before, end = sys.argv[1:]
out = Path(directory)
supplied = (out / 'supplied-id.txt').read_text().strip()
fields = ('conversation_id', 'session_id') if vendor == 'cursor' else ('conversationId',)
rows = (out / 'hooks.jsonl').read_text().splitlines()[int(start):int(end)]
verdict = 'NO HOOK RECEIVED'
with (out / 'verdict.txt').open('a') as report:
    print(f'{label}: {len(rows)} hooks, {int(before)-int(start)} before prompt entry', file=report)
    for line, raw in enumerate(rows, int(start) + 1):
        event = json.loads(raw)
        ids = {k: event[k] for k in fields if k in event}
        matches = [k for k in ids if ids[k] == supplied]
        print(f'line {line}: {json.dumps(ids)}; matching fields {matches}', file=report)
        if line == int(start) + 1:
            verdict = ('SUPPLIED ID SEEN IN FIRST HOOK' if matches else
                       'SUPPLIED ID NOT SEEN; first hook carried ' +
                       ', '.join(str(v) for v in ids.values() if v))
            if not matches and not any(ids.values()):
                verdict += '<no session/conversation ID>'
    print(verdict, file=report)
PY
}

if [[ $vendor == cursor ]]; then
    run_capture cursor "$bin" --new-session-id "$id"
else
    run_capture agy-no-id "$bin"
    run_capture agy-conversation "$bin" --conversation "$id"
fi
cat "$out/verdict.txt"
