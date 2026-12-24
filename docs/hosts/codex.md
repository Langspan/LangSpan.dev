# LangSpan with Codex

**For:** developers who run the Codex CLI and want its sessions coordinated
with other agents in the same repository.
**Covers:** installing LangSpan for Codex, what a Codex session gets, how to
check it, how to remove it, and its limits.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and run Codex once, so that `~/.codex`
exists.

Status: verified on a real host, codex-cli 0.171.0
([evidence](../evidence/codex-real-host/README.md)).

## Install

1. Run setup, which connects every host it finds and starts the coordinator:

   ```sh
   langspan setup
   ```

2. Read the plan it prints and confirm it.
3. Codex runs a new or changed hook only after you approve it. When `codex` is
   on your `PATH`, setup shows LangSpan's hooks and asks about them on their
   own: what they do, then each hook in full. Answer 1 to approve exactly
   those. Your other hooks stay as they are. Without `codex` on your `PATH`, run `/hooks`
   in Codex and review them there.

Without a terminal, `langspan setup --yes` leaves the hooks unapproved and
prints the command that approves the set it showed, such as
`langspan setup --yes --trust-codex-hooks 0123456789abcdef`. If the hooks differ by then, setup
changes nothing, approves none and shows the new set. LangSpan also compares Codex's own hash of
each hook with the one it showed, and approves none when they differ.

The hooks read your prompts, edits, commands and what the commands print. The
other agents in the same repository are shown one short line of each prompt,
the files you name, look at and change, with line numbers and names from the
code, which edits were refused, the results of checks, and the start of a shell
command that changed a file. They send what they see to their own model
provider. LangSpan saves all of that on this computer, and copies of files being
changed for up to a week. It removes secrets it recognizes from prompt lines and
commands, not from those copies. `--prompt-summary off` leaves out the prompt
line. The hooks run outside Codex's sandbox, with your account's access to your
files.

Codex keeps its own record of an approval. `langspan uninstall` leaves it, so
installing the same hooks again needs no new yes. To have Codex ask again,
delete the `[hooks.state]` entries that name `hooks.json` from
`~/.codex/config.toml`.

Setup writes these files:

| File | What LangSpan adds |
| --- | --- |
| `~/.codex/hooks.json` | Hooks for 9 events |
| `~/.codex/config.toml` | A marked `[mcp_servers.langspan]` table |
| `~/.codex/AGENTS.md` | A marked section with the LangSpan skill |
| `~/.agents/skills/langspan-start/SKILL.md` | The skill that starts a swarm, shared with the other tools that read this folder |

`CODEX_HOME` is honored in place of `~/.codex`.

## What the agent sees

Codex runs `langspan hook codex` at these events:

| Event | Tools | What LangSpan does |
| --- | --- | --- |
| `SessionStart` | | Registers the session and adds the full briefing. |
| `UserPromptSubmit` | | Adds what changed since the last briefing, messages, and where the names in the prompt are defined. |
| `PreToolUse` | `apply_patch`, `Bash` | Admits or refuses the edit; holds a commit that would take another session's work; routes a push to the default branch to landing. |
| `PostToolUse` | `apply_patch`, `Bash` | Records the edit and a shell command's changes. |
| `PermissionRequest` | | Reports a swarm member's permission request. The owner answers it in Codex. |
| `Stop` | | Ends the holds the reply still has open, and runs the automatic check when it is on. |
| `SubagentStart` | | Registers the subagent below your session, tells it its own session ID and adds the full briefing. |
| `SubagentStop` | | Ends the subagent's own session, not its parent's. |
| `SessionEnd` | | Ends the session. |

Each subagent Codex starts is a session of its own below yours, so two of them are kept apart like two agents. Two subagents of a real Codex 0.174.0 session sent these events, all but `SubagentStart`. A subagent uses the ID it is told when it calls LangSpan's MCP tools, so that a commit takes its own work alone.

After an update from 0.70.0 or earlier, run `langspan install --apply` and approve the hooks again. Until then LangSpan does not see a Codex subagent end.

A refused edit reaches the agent as Codex's own hook message. From a real
Codex session on 25 November 2026
([full text](../evidence/codex-real-host/README.md#2-a-conflicting-edit)):

```text
editing now: "src/gate.rs"
Command blocked by PreToolUse hook: LangSpan coordination conflict.
```

## Check that it works

Run:

```sh
langspan doctor
```

With trusted user-level hooks, look for lines like these:

```text
ok codex: the LangSpan skill is installed and up to date in ~/.codex/AGENTS.md.
ok codex: user-level hooks installed in ~/.codex/hooks.json for 6 event(s), state directory ~/.local/state/langspan.
ok codex: MCP server `langspan` registered in ~/.codex/config.toml, state directory ~/.local/state/langspan.
```

Doctor compares each LangSpan hook in the project and user hook files with
its recorded trust hash in the user's Codex config. If a hash is stale or
missing, follow the `FIX codex: hook trust` line: run `langspan setup`, or
open Codex at the indicated checkout and review the affected hooks with
`/hooks`.

Then start Codex in a Git repository, send a prompt, and run
`langspan status`: it lists the workspace and the session.

## Remove it

To see what would change, then remove LangSpan's Codex entries:

```sh
langspan uninstall --hosts codex
langspan uninstall --hosts codex --apply
```

Your own settings stay byte for byte. To remove LangSpan entirely, see
[the quickstart](../quickstart.md#remove-langspan).

## Limits

- Codex keys hook trust to the exact path of the checkout. A session resumed
  under another path to the same folder, such as through a symbolic link,
  runs none of LangSpan's hooks and prints no warning. Start and resume Codex
  in the resolved path ([details](../usage/connect-a-native-agent.md#codex-start-and-resume-at-the-resolved-path)).
- When the coordinator sees a file change that no session reported while a
  Codex session is registered, it names that session as the likely cause in
  other sessions' briefings. A hand edit looks the same.
- Codex has no separate read tool, so a session's first edit of a file may
  have no recorded version to check against. The
  [unread-lines check](../concepts/shared-checkout.md#the-checks-before-a-write)
  covers that edit instead.

## Next

- [Quickstart](../quickstart.md): try two agents in one checkout.
- [Connect a native agent](../usage/connect-a-native-agent.md): every install
  option, project installs and the skill.
