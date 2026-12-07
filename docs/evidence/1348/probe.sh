#!/bin/sh
# Which `langspan` MCP entry Claude Code uses when a user-level entry and a
# swarm's entry share the name (#1348). Runs in a scratch CLAUDE_CONFIG_DIR
# without credentials, so no model is reached; `/mcp` in print mode is a
# local command. Every server is a script that logs its arguments and exits.
# Usage: probe.sh SCRATCH_DIR > probe.txt
set -u
S=$1
rm -rf "$S"
mkdir -p "$S/config" "$S/project"
S=$(cd "$S" && pwd -P)
export CLAUDE_CONFIG_DIR="$S/config"
unset ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN CLAUDE_CODE_OAUTH_TOKEN
printf '#!/bin/sh\necho "$*" >> "%s/spawned.log"\nexit 1\n' "$S" > "$S/server.sh"
chmod +x "$S/server.sh"
git init -q "$S/project"
git -C "$S/project" commit -q --allow-empty -m init
git -C "$S/project" worktree add -q "$S/linked" 2>/dev/null
cd "$S/project" || exit 1

run() {
  echo "\$ $*" | sed "s#$S#\$SCRATCH#g"
  "$@" < /dev/null 2>&1 | sed "s#$S#\$SCRATCH#g"
  echo
}
spawned() {
  echo "spawned servers:"
  sed "s#$S#\$SCRATCH#g" "$S/spawned.log" | sort -u
  : > "$S/spawned.log"
  echo
}

echo "claude --version: $(claude --version)"
echo
echo "## 1. User entry alone"
run claude mcp add -s user langspan -- "$S/server.sh" mcp --state-dir "$S/default-state"
run claude mcp add -s user other -- "$S/server.sh" other-user-server
run claude mcp get langspan

echo "## 2. Local-scope entry beside it"
run claude mcp add -s local langspan -- "$S/server.sh" mcp --state-dir "$S/swarm-local"
run claude mcp list
run claude mcp get langspan
echo "## 2a. The same local entry seen from a linked worktree"
cd "$S/linked" || exit 1
run claude mcp get langspan
cd "$S/project" || exit 1
run claude mcp remove -s local langspan

echo "## 3. Project-scope .mcp.json beside it"
printf '{"mcpServers":{"langspan":{"type":"stdio","command":"%s/server.sh","args":["mcp","--state-dir","%s/swarm-project"]}}}\n' "$S" "$S" > .mcp.json
run claude mcp list
run claude mcp get langspan
rm .mcp.json

echo "## 4. --mcp-config beside it"
printf '{"mcpServers":{"langspan":{"type":"stdio","command":"%s/server.sh","args":["mcp","--state-dir","%s/swarm-flag"]}}}\n' "$S" "$S" > "$S/lead-mcp.json"
echo "### 4a. claude mcp list does not take --mcp-config"
run claude mcp list --mcp-config "$S/lead-mcp.json"
run claude --mcp-config="$S/lead-mcp.json" mcp list
: > "$S/spawned.log"
echo "### 4b. Baseline: what a session starts without --mcp-config"
run claude -p /mcp --output-format text
spawned
echo "### 4c. What a session starts with --mcp-config"
run claude -p /mcp --mcp-config "$S/lead-mcp.json" --output-format text
spawned
