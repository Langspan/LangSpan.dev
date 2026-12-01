# LangSpan with Cursor

**For:** developers who run Cursor's agent and want its sessions coordinated
with other agents in the same repository.
**Covers:** installing LangSpan for Cursor, what a Cursor session gets, how to
check it, how to remove it, and its limits.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and open Cursor once, so that `~/.cursor`
exists.

A Cursor worker committed its own edit in a linked Git worktree on 30 November
2026. Its pilot coordinator recorded the worker registering (event 2164),
receiving a briefing (2167), making an edit (2178), and ending its session
(2190). The worker used `langspan commit --mine` to create `2e6ca15d`.
The commit changed only `tests/cursor_pilot_marker.rs`, and its marker test
passed. The operator cleared stale pilot journal entries from earlier attempts
before this run. [Cursor worker pilot](https://github.com/Langspan/LangSpan.dev/issues/980)

## Install

1. Run setup, which connects every host it finds and starts the coordinator:

   ```sh
   langspan setup
   ```

2. Read the plan it prints and confirm it.
3. In Cursor, approve the MCP server `langspan` when Cursor asks.
4. Cursor reads the LangSpan skill as a project rule, not a user file. To add
   it, run this in each project, with the workspace ID that `langspan status`
   shows:

   ```sh
   langspan hooks install cursor --workspace ID --root . --skill --apply
   ```

Setup writes these files:

| File | What LangSpan adds |
| --- | --- |
| `~/.cursor/hooks.json` | Hooks for 6 events |
| `~/.cursor/mcp.json` | The MCP server `langspan` |

## What the agent sees

Cursor runs `langspan hook cursor` at these events:

| Event | Tools | What LangSpan does |
| --- | --- | --- |
| `sessionStart` | | Registers the session and adds the full briefing. |
| `beforeSubmitPrompt` | | Adds what changed since the last briefing. |
| `preToolUse` | `Write`, `Delete`, `Shell` | Admits or refuses the edit, and holds a commit that would take another session's work. |
| `postToolUse` | the same, and `Read`, `Grep` | Records the version read or written and a shell command's changes. |
| `postToolUseFailure` | `Write`, `Delete`, `Shell` | Ends the hold of a tool call that failed. |
| `sessionEnd` | | Ends the session. |

## Check that it works

Run:

```sh
langspan doctor
```

Look for two `ok` lines for Cursor. From a run of a trunk build of 0.16.2,
with the home directory shown as `~`:

```text
ok cursor: user-level hooks installed in ~/.cursor/hooks.json for 6 event(s), state directory ~/.local/state/langspan.
ok cursor: MCP server `langspan` registered in ~/.cursor/mcp.json, state directory ~/.local/state/langspan.
```

These lines show the files are in place. A real Cursor CLI capture for
cursor-agent 2026.12.01-2cce722 is in
[fixtures/cursor-cli-2026.12.01-2cce722](../../fixtures/cursor-cli-2026.12.01-2cce722/README.md);
the editor is not yet verified.

## Remove it

To see what would change, then remove LangSpan's Cursor entries:

```sh
langspan uninstall --hosts cursor
langspan uninstall --hosts cursor --apply
```

A hooks or MCP file left holding nothing else is removed; a file with your
own settings keeps them byte for byte.

## Limits

- The CLI capture covers held `Write` refusal and Read/Write/Shell lifecycle
  hooks. Still open: `beforeSubmitPrompt` under `-p`, model quotes of
  briefings and refusals, a live dual Claude Code + Cursor host turn, and
  the editor. [Capture README](../../fixtures/cursor-cli-2026.12.01-2cce722/README.md);
  [issue #12](https://github.com/Langspan/LangSpan.dev/issues/12).
- The skill is a project rule, so each project needs its own
  `hooks install cursor --skill`.

## Next

- [Quickstart](../quickstart.md): try two agents in one checkout.
- [Connect a native agent](../usage/connect-a-native-agent.md): every install
  option and project installs.
