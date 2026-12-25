# ADR 0066: Grok Build's native hooks

**Status:** Implementation decision, 12 December 2026 (issue #1374; part of issue #1201).

## Context

Grok Build 1.0.104 imports hooks from `~/.claude/settings.json` by default
through the `hooks` setting in `[compat.claude]`. Grok ignores
`asyncRewake` and runs the handler in the foreground. LangSpan's imported
between-steps watcher stalled each prompt for up to its 21-minute timeout
(the watcher was removed on 23 December 2026).

Grok sets `GROK_HOOK_EVENT`, `GROK_HOOK_NAME`, `GROK_SESSION_ID` and
`GROK_WORKSPACE_ROOT` for every hook, including imported commands. The
runner reserves these variables and strips overrides from hook definitions.

### Sources

- Grok Build 1.0.104 bundled user guide, `10-hooks.md`, sections “Hook
  Events”, “Unsupported Handler Fields” and “Runner-injected variables”.
- Grok Build 1.0.116 bundled user guide, `10-hooks.md`, sections “Input”
  and “Output (Blocking Hooks)”.
- Grok Build 1.0.104 bundled user guide, `26-config-reference.md`, entry
  for `compat.claude.hooks` and its environment override.

## Decision

### Installation

When detecting Grok, setup uses the directory an absolute `$GROK_HOME`
names, also when Grok has not made it yet: Grok reads its hooks there. A
relative path or a file is ignored, and detection uses `~/.grok`.
Setup installs hooks at `hooks/langspan.json` under the detected home.
First run and setup also recognize the Grok executable before its home
exists. When Grok is selected, the plan includes its hooks at the same
path. Applying the plan creates the directory.
It copies the Claude Code user-level hook groups for events Grok lists and
adds `SubagentStart` and `PermissionDenied`. It leaves out `PostToolBatch`.
By Grok's guide the `NotebookEdit` in its tool matchers also stands for
`hashline_edit`. The guide does not say what that tool is given, so LangSpan
holds nothing for it and tells the agent that the change was not checked. Each
command carries `--caller grok` and the marker `# langspan-managed:grok:v1`.
Uninstall removes those entries and deletes the file if they were its only
contents.

### Identity

A session's ID is `grok.<session_id>` (issue #1201). Before 24 December 2026
it was `claude-code.<session_id>`; sessions stored under such an ID keep it.

A Grok subagent has a `session_id` of its own. `SubagentStart` arrives in
the parent's session and names the subagent in `agent_id`; no later event
names the parent. LangSpan registers the subagent below its parent at that
event, and the coordinator keeps a session's parent when the session is
registered again without one. `SubagentStop` arrives in the subagent's own
session, with the same ID in `agent_id`, and ends that session.

### Tools

Grok matches the Claude Code tool names in the hook groups against its own
tools, but sends its own names and fields. The hook reads them as the
Claude Code tool of the same kind:

| Grok Build | Read as | Fields |
| --- | --- | --- |
| `search_replace` | `Edit` | `file_path`, `old_string`, `new_string`, `replace_all` |
| `write` | `Write` | `file_path`, `content` |
| `read_file` | `Read` | `target_file`, `offset`, `limit` |
| `grep` | `Grep` | `pattern`, `path` |
| `run_terminal_command` | `Bash` | `command` |

When Grok cuts a tool input over 128 KiB (`toolInputTruncated`), the edit
holds the whole file and the cut text is not read. A cut `write` still counts
as one of the whole file, so it is refused when the agent never read it.

Grok also sends `PostToolUse` for an edit or a read that failed. An edit counts
as the agent's only when its result holds `EditsApplied`, and a read only when
it holds `FileContent`. A result over 128 KiB comes as the text the model
reads: an edit then counts when that text says the file was updated, created or
written. `PermissionDenied` ends the call it names, so an edit that Grok's own
permissions deny holds nothing. A denied command never ran, so its call is
closed without a comparison: a change made meanwhile is not the agent's, and
the call contests no other session's change.

A command that started with `block_until_ms: 0`, or that Grok reports with
`isBackgrounded`, may still run after its call returned. LangSpan treats it as
Claude Code's `run_in_background` ([ADR 0011](0011-shell-writes.md)).
Grok is not known to keep the command in its shell's arguments, so LangSpan
does not take a missing process for the end of the command.

A refusal uses
`hookSpecificOutput` with `permissionDecision: "deny"` and a reason, the
form Grok's guide gives under “Output (Blocking Hooks)”.

### Where Grok's agent is told something

Grok's guide says that `additionalContext` reaches the agent with a tool's
result and as a subagent starts, and that the text of `SessionStart` and of an
allowed `UserPromptSubmit` is thrown away. So those two record the session and
its prompt but deliver nothing. The start briefing, with a handoff and the
messages that wait, comes with the session's first tool result, and later
messages with the next one, of any tool, also when the call failed: the hooks
after a tool are installed without a matcher. A subagent is briefed at `SubagentStart`. A message
counts as delivered only then. A session that uses no tool is told nothing, and
its messages stay pending. LangSpan says nothing at `Stop`, where Grok would
show it, because it would keep the agent going.

### The Grok env guard

When `GROK_HOOK_EVENT` has a value, a `claude-code` hook without
`--caller grok` drains stdin and exits 0. Only the native entry acts on
each event. Doctor warns if the variable is exported in its own
environment, since Claude Code would inherit it and skip its hooks.

### Grok's config

LangSpan never writes `~/.grok/config.toml`. Turning off Claude hook import
would also disable the user's unrelated Claude Code hooks inside Grok.
When import is on, setup and doctor warn without failing and print the
setting the user can add:

```toml
[compat.claude]
hooks = false
```

An empty `GROK_CLAUDE_HOOKS_ENABLED` counts as unset. The config then
decides whether Grok imports the hooks.

## What a real session showed

A headless Grok Build 1.0.116 session on 23 December 2026 edited one file
through two subagents. Until then the hook turned every Grok edit away as
an unknown tool. [`fixtures/grok-build-1.0.116.jsonl`](../../fixtures/grok-build-1.0.116.jsonl)
holds 29 of its 53 events in their order. User-level hooks ran in headless
mode, and `PreToolUse` came before each change reached the disk. The
left-out events are reads of LangSpan's own skills, a directory listing and
the subagent launches, five of which Grok's own auto mode denied. Paths and
IDs are replaced; nothing else is changed.

That session also said "Hooks loaded with 1 error". Grok's guide gives an error
for each handler that sets `asyncRewake`. The one that did was LangSpan's own
watcher in `~/.claude/settings.json`, which a new
install no longer adds and doesn't remove either.

In a second session the first edit was refused with a recorded LangSpan
answer. Grok did not make it: the file was unchanged at the next event, no
`PostToolUse` came for the call, and Grok read the file again and then edited.
[`fixtures/grok-build-1.0.116-refused.jsonl`](../../fixtures/grok-build-1.0.116-refused.jsonl)
holds those five events. Grok gave its agent only the first 256 characters of
the reason, then `… [+122 chars]`: what to do next was in the part it left out.

A third session gave the text of each event a code word of its own. Grok's
record of what the agent was given held the words of `PreToolUse`,
`PostToolUse`, `PostToolUseFailure` and `SubagentStart`, and not those of
`SessionStart` and `UserPromptSubmit`: what the guide says. The agent wrote the
first three down. Its subagent ended on an error of the service before it could
answer. `write` answered in the hook event with `EditsApplied`.

## What is unverified

- The cut tool input, the cut result and the background command: they follow
  Grok's guide.
- A failed edit in a hook event. Its form is the one Grok 1.0.116 keeps in its
  own session files: `NoMatchesFound`, `MultipleMatchesFound` or `InvalidInput`
  in place of `EditsApplied`. There, `write` answers in the same form.
- `PermissionDenied` for an edit: the session showed it only for the start of a
  subagent.
- Folder trust for hooks of a project.
- That a subagent acts on the text of its start. It was given the text, in one
  session.
- That Grok runs the hooks for `hashline_edit`. No session used it.

## Consequences

Later installers must keep recognizing the native file and its marker
so uninstall can remove earlier entries. After an upgrade, imported hooks
already use the guard. Until the user reruns install, Grok has no native
LangSpan hooks to run. Doctor reports the missing install.
