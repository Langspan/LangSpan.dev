# LangSpan with Antigravity

**For:** developers who run Google's Antigravity (its App, CLI `agy` or IDE)
and want its sessions coordinated with other agents in the same repository.
**Covers:** installing LangSpan for Antigravity, what a session gets, how to
check it, how to remove it, and its limits.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and run Antigravity once, so that
`~/.gemini/config` exists.

Status: verified on a real host, Antigravity CLI `agy` 1.5.14, for edit
admission, conflict and stale-source refusals, and the install
([evidence](https://github.com/Langspan/LangSpan.dev/issues/110#issuecomment-7182408496)).
In a 1.5.25 session, two subagents edited one function: LangSpan stopped the
second once because the file had changed, it read the file again, and both
changes were kept. Linked worktrees and mixed-host runs aren't observed yet.

## Install

1. Run setup, which connects every host it finds and starts the coordinator:

   ```sh
   langspan setup
   ```

   It finds Antigravity by its App, CLI or IDE, not by `~/.gemini`, which other
   Google tools also use. If the plan doesn't name it, add
   `--hosts antigravity` and any other host you use.
2. Read the plan it prints and confirm it.

Setup writes these files:

| File | What LangSpan adds |
| --- | --- |
| `~/.gemini/config/hooks.json` | A hook definition named `langspan` for 4 events, beside your own |
| `~/.gemini/config/mcp_config.json` | The MCP server `langspan` |
| `~/.gemini/config/rules/langspan.md` | The LangSpan skill, as an always-on rule |
| `~/.agents/skills/langspan-start/SKILL.md` | The skill that starts a swarm, shared with the other tools that read this folder |

Antigravity's App, CLI and IDE all read these files.

With a user install and a project install, `/hooks` lists the groups
`langspan` (global) and `langspan-project` (workspace).

An `agy` swarm member joins at its first `SessionStart`, or at the first model
call of a prompt when no `SessionStart` came first. A message to the ID it was
reserved under reaches the session that joined; before the member joins, such
a message is refused with that reason. If another user-level hook group runs
LangSpan for a different coordinator, `langspan swarm start` warns, or refuses
and names the file, the group and the event to put right.

## What the agent sees

Antigravity runs `langspan hook antigravity --event EVENT` at these events,
each with a 5-second timeout:

| Event | Tools | What LangSpan does |
| --- | --- | --- |
| `SessionStart` | | Registers the session and adds the briefing as a system message. |
| `PreInvocation` | | Before each model call, adds news from peers since the session was last told. |
| `PreToolUse` | `edit_file`, `write_file`, `write_to_file`, `replace_file_content`, `multi_replace_file_content`, `run_command` | Answers `deny` with a labeled reason for a conflict or stale source, and `allow` otherwise. |
| `PostToolUse` | the same, and `read_file`, `view_file` | Records the version read or written and a shell command's changes. |

`allow` passes the call on to Antigravity's own permission policy; the hook
never approves a call by itself.

A `write_file` or `write_to_file` of a file that is already on disk, and that
this session has not read, is refused once. The reason says to read the file
again and merge. The same write sent again is allowed through to Antigravity's
own policy. A `read_file` or `view_file` of the current file admits the write;
if the file changes after that read, the write is refused.

## Check that it works

Run:

```sh
langspan doctor
```

Look for three `ok` lines for Antigravity. With the home directory shown as `~`:

```text
ok antigravity: the LangSpan skill is installed and up to date in ~/.gemini/config/rules/langspan.md.
ok antigravity: user-level hooks installed in ~/.gemini/config/hooks.json for 4 event(s), state directory ~/.local/state/langspan.
ok antigravity: MCP server `langspan` registered in ~/.gemini/config/mcp_config.json, state directory ~/.local/state/langspan.
```

If `doctor` reports that a matcher doesn't name the tools this version
handles, an earlier install wrote it: run setup again.

## Remove it

To see what would change, then remove LangSpan's Antigravity entries:

```sh
langspan uninstall --hosts antigravity
langspan uninstall --hosts antigravity --apply
```

Your own hook definitions and settings stay byte for byte.

## Limits

- `admit --ttl-ms` is capped at 60 seconds.
- A resumed conversation (`--conversation`) sends no `SessionStart`; its first
  `PreInvocation` registers it.
- Antigravity has no session-end event, so LangSpan isn't told when a
  conversation ends.

## Next

- [Quickstart](../quickstart.md): try two agents in one checkout.
- [Antigravity in the connect guide](../usage/connect-a-native-agent.md#antigravity)
  and [ADR 0035](../adr/0035-antigravity-adapter.md): the sources and what is
  still unverified.
