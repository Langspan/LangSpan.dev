# LangSpan with Claude Code

**For:** developers who run Claude Code and want its sessions coordinated with
other agents in the same repository.
**Covers:** installing LangSpan for Claude Code, what a Claude Code session
gets, how to check it, how to remove it, and its limits.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and start Claude Code once, so that
`~/.claude.json` exists.

Status: verified on a real host
([evidence](../evidence/m2-claude-code/README.md)).

## Install

1. Close Claude Code. Install writes `~/.claude.json`, and Claude Code can
   overwrite a change made while it runs.
2. Run setup, which connects every host it finds and starts the coordinator:

   ```sh
   langspan setup
   ```

3. Read the plan it prints and confirm it. To see each file's full text
   first, run `langspan setup --verbose`.

Setup writes these files:

| File | What LangSpan adds |
| --- | --- |
| `~/.claude/settings.json` | Hooks for 10 events |
| `~/.claude.json` | The MCP server `langspan` |
| `~/.claude/skills/langspan/SKILL.md` | The LangSpan skill, with `langspan-land`, `langspan-recover`, `langspan-shared-commit` and `langspan-wcp` in sibling directories |

To use the Claude Code plugin instead of setup, see
[the plugin](../install.md#use-the-claude-code-plugin). With both, the plugin's
hooks stay out of the way of setup's, and the next `langspan setup` removes
setup's own hooks and MCP entry from Claude Code and keeps the status line.

## Grok Build

When Grok Build is present, install writes `~/.grok/hooks/langspan.json`.
Grok runs every hook in the foreground, so this file omits the between-steps
watcher. Grok sets `GROK_HOOK_EVENT` even for imported Claude Code hooks.
LangSpan's imported hooks drain stdin and exit. Only the native entries act, and
their sessions appear as Claude Code. Doctor reports a missing native file.

LangSpan never edits `~/.grok/config.toml`. When Grok imports Claude Code
hooks, setup and doctor warn. Import can stay on. To turn it off, add:

```toml
[compat.claude]
hooks = false
```

## What the agent sees

Claude Code runs `langspan hook claude-code` at these events:

| Event | Tools | What LangSpan does |
| --- | --- | --- |
| `SessionStart` | | Registers the session and adds the full briefing. |
| `UserPromptSubmit` | | Adds what changed since the last briefing, messages, and where the names in the prompt are defined. |
| `PreToolUse` | `Edit`, `Write`, `MultiEdit`, `NotebookEdit`, `Bash` | Admits or refuses the edit; holds a commit that would take another session's work; routes a push to the default branch to landing. |
| `PostToolUse` | the same, and `Read`, `Grep` | Records the version read or written and a shell command's changes; tells interface notices and messages between steps. |
| `PostToolUseFailure` | `Edit`, `Write`, `MultiEdit`, `NotebookEdit`, `Bash` | Ends the hold of a tool call that failed. |
| `PostToolBatch` | | Runs the automatic check after a batch of writes, when it is on. |
| `Stop`, `StopFailure` | | Ends the holds the reply still has open. |
| `SubagentStop` | | Ends the subagent's holds and its session. |
| `SessionEnd` | | Ends the session and leaves its trail. |

The MCP server gives the agent the `langspan_*` tools
([MCP tools](../usage/mcp.md)). The skill tells the agent what each notice
means and the one thing to do about it.

## Check that it works

Run:

```sh
langspan doctor
```

Look for three `ok` lines for Claude Code. From a run of a trunk build of
0.16.2, with the home directory shown as `~`:

```text
ok claude-code: the LangSpan skill is installed and up to date in ~/.claude/skills/langspan/SKILL.md.
ok claude-code: user-level hooks installed in ~/.claude/settings.json for 10 event(s), state directory ~/.local/state/langspan.
ok claude-code: MCP server `langspan` registered in ~/.claude.json, state directory ~/.local/state/langspan.
```

Then open Claude Code in a Git repository and send a prompt. Run
`langspan status`: it lists the workspace and the session. When another
session works in the same checkout, the briefing in each session's context
starts with `LangSpan: other agent sessions are working in this repository.`

## Remove it

To see what would change, then remove LangSpan's Claude Code entries:

```sh
langspan uninstall --hosts claude-code
langspan uninstall --hosts claude-code --apply
```

Your own settings stay byte for byte, and `~/.claude.json` is never removed.
To remove LangSpan entirely, see [the quickstart](../quickstart.md#remove-langspan).

## Limits

- Coordination covers tools that go through the hooks. A write from another
  program, or a shell write the parser can't name, can bypass it.
- Claude Code reads its hooks when a session starts. Start a new session
  after you install or upgrade.
- If `~/.claude.json` is missing, install writes the hooks but not the MCP
  server. Start Claude Code once, close it, and run setup again.

## Next

- [Quickstart](../quickstart.md): try two agents in one checkout.
- [A status line in Claude Code](../usage/connect-a-native-agent.md#a-status-line-in-claude-code)
- [Connect a native agent](../usage/connect-a-native-agent.md): every install
  option, project installs and the skill.
