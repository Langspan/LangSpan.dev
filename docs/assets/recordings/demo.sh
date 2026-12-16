# Sourced by story.tape: builds langspan, then makes a scratch home, a
# repository with a local origin and a coordinator, all under one temp dir.
# Bare `langspan` gets an explicit --home, so connecting never installs or
# restarts the login user's coordinator service.
set -u
repo=$(git rev-parse --show-toplevel)
cargo build --release --quiet --bin langspan --manifest-path "$repo/Cargo.toml"
target=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo/Cargo.toml" | jq -r .target_directory)
tmux_bin=$(command -v tmux)
base=$(mktemp -d /tmp/lsr.XXXX)
home="$base/home"
mkdir -p "$home/.claude" "$base/bin" "$base/t" "$base/work/src" "$base/work/.langspan"
ln -s "$target/release/langspan" "$base/bin/langspan"
ln -s "$tmux_bin" "$base/bin/tmux"
cp "$repo/docs/assets/recordings/stand-in.sh" "$base/bin/claude"
chmod +x "$base/bin/claude"
printf '{}\n' > "$home/.claude.json"
for name in $(compgen -e); do
  case "$name" in CLAUDE*|CODEX*|LANGSPAN*|TMUX*|XDG_*) unset "$name" ;; esac
done
export HOME="$home" PATH="$base/bin:/usr/bin:/bin" TMUX_TMPDIR="$base/t"
export LANGSPAN_STATE_DIR="$HOME/.local/state/langspan" STORY_BASE="$base"
export GIT_AUTHOR_NAME=Demo GIT_AUTHOR_EMAIL=demo@example.invalid
export GIT_COMMITTER_NAME=Demo GIT_COMMITTER_EMAIL=demo@example.invalid
export GIT_AUTHOR_DATE=2026-12-16T09:00:00Z GIT_COMMITTER_DATE=2026-12-16T09:00:00Z
git init --quiet --bare -b main "$base/origin.git"
cd "$base/work"
printf ':root {\n  --bg: #ffffff;\n  --fg: #1f2328;\n}\n' > src/theme.css
printf 'export const settings = { theme: "light" };\n' > src/settings.ts
printf '{"version": 1, "onto": "main", "remote": "origin", "gate": ["grep", "-q", "-e", "--bg: #0d1117;", "src/theme.css"], "timeout_s": 30}\n' > .langspan/land.json
git init --quiet -b main
git add .
git commit --quiet -m "chore: start the app"
git remote add origin "$base/origin.git"
git push --quiet origin main
langspan daemon --state-dir "$LANGSPAN_STATE_DIR" > "$base/daemon.log" 2>&1 &
until grep -q daemon_ready "$base/daemon.log"; do sleep 0.2; done
langspan() { command langspan --home "$HOME" "$@"; }
PS1='$ '
clear
