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

## The fix

The fix leaves the swarm launcher and the state directory resolution
unchanged: an explicit `--state-dir` still wins over `LANGSPAN_STATE_DIR`.
Instead, `langspan setup` no longer writes `--state-dir` into the
user-level MCP entry, the user-level hooks of Claude Code, Codex and
Cursor, or the status line when the directory is the default under HOME,
with `XDG_STATE_HOME` unset or empty. Those entries then resolve the
directory as the plugin's do: `LANGSPAN_STATE_DIR`, then the default. A
swarm lead's pane inherits that variable from the tmux server, so its
user-level `langspan` server reaches the swarm's coordinator. Any other
directory stays named. That includes a directory under `XDG_STATE_HOME`,
which a host started without that variable would miss.

An entry from an earlier version that names the default directory is
still recognised as LangSpan's. `langspan hosts` and the setup guide
report it as needing an update, `langspan doctor` names it, and
`langspan setup` or `install --apply` rewrites it.

Two tests in `tests/user_install.rs` cover this. The first,
`a_user_mcp_entry_for_the_default_state_dir_follows_langspan_state_dir`,
installs into a scratch home and starts a coordinator in a non-default
state directory. It runs the installed entry's command with
`LANGSPAN_STATE_DIR` set to that directory and calls `langspan_status`
over MCP. Before the fix the call failed with `coordination unavailable`,
because the entry named the default directory. After the fix it succeeds,
and neither the entry nor the hooks name a state directory. The second,
`an_entry_naming_the_default_state_dir_is_outdated_and_install_rewrites_it`,
writes entries in the earlier form, checks that they are reported as
outdated, installs again, and checks that the files match a fresh install.

The test assumes that Claude Code passes its own environment to a stdio
server it starts. The probe above does not check this, and
[probe.sh](probe.sh) was not run again for the fix.
