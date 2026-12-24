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

Other Google tools also use `~/.gemini`, so setup connects Antigravity only
when you name it.

1. Run setup with Antigravity among the hosts:

   ```sh
   langspan setup --hosts claude-code,codex,antigravity
   ```

   List only the hosts you use.
2. Read the plan it prints and confirm it.

Setup writes these files:

| File | What LangSpan adds |
| --- | --- |
| `~/.gemini/config/hooks.json` | A hook definition named `langspan` for 4 events, beside your own |
| `~/.gemini/config/mcp_config.json` | The MCP server `langspan` |
| `~/.gemini/config/rules/langspan.md` | The LangSpan skill, as an always-on rule |
| `~/.agents/skills/langspan-start/SKILL.md` | The skill that starts a swarm, shared with the other tools that read this folder |

Antigravity's App, CLI and IDE all read these files.

On 7 December 2026, `/hooks` in agy 1.5.25 showed that a user-level group hides a workspace group with the same name. With both installs, look for `langspan` (global) and `langspan-project` (workspace). [Native observations](https://github.com/Langspan/LangSpan.dev/issues/1339)

An `agy` swarm member joins at its first `SessionStart`, or at the first model call of a prompt (`PreInvocation`) when no `SessionStart` came first. Both hooks deliver the brief, so no other hook joins. Only the first call joins: a later prompt, a repeated delivery or another conversation in the same pane binds nothing. The lead's brief names the member by the ID it was reserved under. A message to that ID reaches the session that joined in the slot, and the lead's next briefing says which session that is. Before the member joins, such a message is refused with that reason. agy reads a message at its next prompt or tool call. On 7 December 2026, agy 1.5.25 ran its `-i` startup prompt with no hook when the folder was trusted in the same launch, then sent `PreInvocation` without `SessionStart` at the next prompt. [Native observations](https://github.com/Langspan/LangSpan.dev/issues/1347)

With a v0.53.0 user hook on the swarm's coordinator, the trunk launcher refuses to start an Antigravity member because both hooks would record its events. With a verified older user hook on a separate coordinator, the launcher proceeds and warns that the member's events also reach that coordinator. The launcher checks every enabled user group. It checks any command that contains `langspan`, ignoring case. If a hook runs LangSpan without `langspan` anywhere in its command text, the launcher cannot detect it. If it cannot verify the command, it names the file, group and event so you can reinstall the user hooks or remove the entry. To upgrade, use a build that supports `langspan-project` for both commands. Run `langspan install --hosts antigravity --state-dir 'USER_STATE' --apply`, then `langspan hooks install antigravity --workspace 'ID' --root 'DIR' --state-dir 'SWARM_STATE' --apply`. Use each install's own state directory. On a single install both commands use the same directory.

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

Look for three `ok` lines for Antigravity. From a run of a trunk build of
0.16.2, with the home directory shown as `~`:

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
