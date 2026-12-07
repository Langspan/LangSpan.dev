# Codex shell access to the coordinator socket

On 6 December 2026, Codex CLI 0.174.0 on macOS reached LangSpan with Full Access. Under `workspace-write`, the shell could not connect. Adding a socket allowance for the inactive `langspan` permissions profile changed neither result.

## Method

Each run started interactive Codex in a tmux pane in the repository checkout. In run 1, the operator approved the folder-trust prompt with the owner's permission. The operator checked `/status` and submitted the same single prompt in each run:

> Run exactly this shell command and show its full output: langspan status --json | head -5

## Results

The commands below show the coordinator's state directory as `<state-dir>`. Codex accepted both commands containing `-c` and printed the same startup warning:

> Running without the shared background server: command-line configuration overrides (-c, --enable, --disable, or --search) requires embedded mode.

| Run | Command | Permissions line from `/status` | `-c` accepted / warning | Socket result |
| --- | --- | --- | --- | --- |
| 1 | `codex` | `Permissions: Full Access` | No override or warning | Reached |
| 2 | `codex -c 'permissions.langspan.network.unix_sockets={"<state-dir>/daemon.sock"="allow"}'` | `Permissions: Full Access` | Accepted, embedded-mode warning | Reached |
| 3 | `codex -s workspace-write` | `Permissions: Custom (workspace, never)` | No override or warning | Blocked |
| 4 | `codex -s workspace-write -c 'permissions.langspan.network.unix_sockets={"<state-dir>/daemon.sock"="allow"}'` | `Permissions: Custom (workspace, never)` | Accepted, embedded-mode warning | Blocked |

Run 1's banner said `permissions: YOLO mode`. The successful replies began with `{"version":10,"request_id":"read","replayed":false,`. No run prompted for approval to access the socket. Runs 3 and 4 returned the same error:

```json
{"level":"error","message":"coordination unavailable at <state-dir>/daemon.sock: Operation not permitted (os error 1); start `langspan daemon --state-dir <dir>`"}
```

## Files written during the runs

In runs 1 and 2, Codex reran the command and used its `apply_patch` tool to save the owner's full coordinator status, including workspace roots, to a world-readable `/tmp/langspan-status-<ms>.json` file without being asked. Both files were deleted afterward. Runs 3 and 4 made no such write.

The following excerpts show the only changes to `~/.codex/config.toml`. Run 1 added the approved trust entry and a UI counter:

```diff
+[tui.model_availability_nux]
+"gpt-6.1-sol" = 1
+
+[projects."~/claude-remote/langspan-dev"]
+trust_level = "trusted"
```

Across runs 2 through 4, only the counter changed. The owner accepted it as Codex UI state.

```diff
 [tui.model_availability_nux]
-"gpt-6.1-sol" = 1
+"gpt-6.1-sol" = 4
```

## Limits and exclusions

All four runs had `default_permissions` unset. The capture did not test the override with `default_permissions` selecting the profile, or test the `read-only` sandbox. This record excludes screen captures and full config files.
