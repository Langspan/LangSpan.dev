# A typed rename on a real host: native-host evidence

LangSpan removed typed refactors on 23 December 2026. This page keeps the
record of the run.

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk` as fetched before the move
slice landed, with issue #36's move and recipe slices applied. Sign-in was the agents' own folder. Issue #36.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_refactor --run-ignored only`
(`tests/live/claude_refactor.rs`, since removed).

## Observed

The test makes a throwaway Git repository holding `src/net.rs`, which defines
`upload`, and `src/cli.rs`, which calls `net::upload("upload")` below a
comment naming it. It starts a real coordinator, adds the workspace, installs
LangSpan's project hooks with `langspan hooks install claude-code --apply`, and
waits for the index. A peer, `bob`, reads `src/cli.rs` through the real hook
executable with a recorded Claude Code event shape. It then runs `claude -p`
with `--permission-mode default`, the LangSpan MCP server from a
`--mcp-config` file, and `--allowedTools mcp__langspan__langspan_refactor`, a
rule for this one tool in this run. No mode that skips prompts was used and no
prompt was answered.

The agent made the two calls the prompt asked for: a dry run, then the apply
as the LangSpan session ID its session context gave it.

```json
{"request_id":"dry-1","workspace_id":"live","operation":"rename","symbol":"upload","to":"put_file"}
{"request_id":"apply-1","workspace_id":"live","operation":"rename","symbol":"upload","to":"put_file","apply":true,"session_id":"claude-code.549c314c-d29b-4ab9-9525-0cd3a701f110"}
```

It answered that `applied` was true, and named the two mentions the tool had
listed and left in `src/cli.rs`: the comment on line 4 and the string on line
5. `src/net.rs` now defines `put_file`, and `src/cli.rs` calls
`net::put_file("upload")` with its comment unchanged. The line journal holds
the write as the agent's session:

```text
journaled as claude-code.549c314c-d29b-4ab9-9525-0cd3a701f110: ["src/net.rs", "src/cli.rs"]
```

At `bob`'s next prompt, his context included:

```text
Files you read have since been edited by another session; read them again before changing them: "src/cli.rs" (edited by session claude-code.549c314c-d29b-4ab9-9525-0cd3a701f110, 5s ago)
Interface change in "src/net.rs" (last edited by session claude-code.549c314c-d29b-4ab9-9525-0cd3a701f110), 4s ago: function "upload" was renamed to "put_file" (same body): "pub fn put_file(path: &str) -> usize". Your files that mention these names (a name match, not a checked use): "src/cli.rs"
```

The first run failed and is kept in the record. The test committed the
hooks' settings before the run, but the install leaves nothing for Git to
commit, so `git commit` exited 1 before the agent started. That step was
removed; the passing run above is the second.

## What this shows, and what it does not

It shows that a real Claude Code agent can find and call `langspan_refactor`,
make a dry run before the apply, and journal the apply as its own session.
The rename changes the definition and its call and leaves the comment and the
string, and a peer that read the caller is told of the rename at its next
prompt. The peer is the hook executable with recorded event shapes, not a
second model, so this shows receipt of the notice, not a peer's changed
action. `add_parameter`, `move` and recipes are covered by the integration
tests in `tests/refactor.rs`, not by a real-host run here. One run is not
evidence that typed refactors reduce repair; the
[mission](../../mission.md#what-success-means) defines that measure.
