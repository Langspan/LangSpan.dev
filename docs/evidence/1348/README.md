# Which `langspan` MCP entry a swarm lead's Claude Code uses

On 7 December 2026, [probe.sh](probe.sh) asked Claude Code 2.1.337 on macOS
which `langspan` MCP server it uses when the user-level entry, written by
`langspan setup`, names one state directory and a second entry with the same
name names a swarm's. The [recorded output](probe.txt) replaces the scratch
directory with `$SCRATCH`.

The probe uses a scratch `CLAUDE_CONFIG_DIR` with no credentials, so no
model is reached. Each server is a script that records its arguments and
exits; "spawned servers" lists what Claude Code started.

## Results

| Second entry | Used by Claude Code | Notes |
| --- | --- | --- |
| Local scope (`claude mcp add -s local`) | The local entry | Claude Code keys it by the main repository's path. A linked worktree of the same repository also sees it (section 2a), so every Claude session in any worktree of the repository would reach the swarm's coordinator. |
| Project `.mcp.json`, not approved | The user entry | The project entry waits for approval. |
| `--mcp-config FILE` | The `--mcp-config` entry | Only for the process started with the flag. The user's other servers still start (section 4c). |

`claude mcp list` and `claude mcp get` don't accept `--mcp-config`, and
`claude --mcp-config=FILE mcp list` ignores the file (section 4a). Sections
4b and 4c therefore run `claude -p /mcp`, a local command, and read which
servers were started.

## What this shows

A `--mcp-config` file given to the swarm's Claude Code panes replaces the
user-level `langspan` entry for those panes only, without
`--strict-mcp-config`. A local-scope entry also wins, but reaches Claude
sessions outside the swarm in every worktree of the repository and stays in
the user's `~/.claude.json` if the swarm ends without cleanup.

This run shows which server Claude Code starts. It does not show a swarm
lead calling a tool through it.
