# ADR 0066: Grok Build's native hooks

**Status:** Implementation decision, 12 December 2026 (issue #1374; part of issue #1201).

## Context

Grok Build 1.0.104 imports hooks from `~/.claude/settings.json` by default
through the `hooks` setting in `[compat.claude]`. Grok ignores
`asyncRewake` and runs the handler in the foreground. LangSpan's imported
between-steps watcher stalled each prompt for up to its 21-minute timeout.

Grok sets `GROK_HOOK_EVENT`, `GROK_HOOK_NAME`, `GROK_SESSION_ID` and
`GROK_WORKSPACE_ROOT` for every hook, including imported commands. The
runner reserves these variables and strips overrides from hook definitions.

### Sources

- Grok Build 1.0.104 bundled user guide, `10-hooks.md`, sections “Hook
  Events”, “Unsupported Handler Fields” and “Runner-injected variables”.
- Grok Build 1.0.104 bundled user guide, `26-config-reference.md`, entry
  for `compat.claude.hooks` and its environment override.

## Decision

### Installation

When detecting Grok, setup honors `$GROK_HOME` only if it names an
existing absolute directory. Otherwise detection uses `~/.grok`.
Setup installs hooks at `hooks/langspan.json` under the detected home.
First run and setup also recognize the Grok executable before its home
exists. When Grok is selected, the plan includes its hooks at the same
path. Applying the plan creates the directory.
It copies the Claude Code user-level hook groups for events Grok lists.
It leaves out `PostToolBatch` and the between-steps watcher. Each command
carries `--caller grok` and the marker `# langspan-managed:grok:v1`.
Uninstall removes those entries and deletes the file if they were its
only contents.

### Identity

The coordinator records these sessions as Claude Code. Issue #1201 tracks
native Grok attribution.

### The Grok env guard

When `GROK_HOOK_EVENT` has a value, a `claude-code` hook without
`--caller grok` drains stdin and exits 0. This also covers the imported
watcher. Only the native entry acts on each event. Doctor warns if the
variable is exported in its own environment, since Claude Code would
inherit it and skip its hooks.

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

## What is unverified

No live Grok session was run for this decision. Folder trust and hook
behavior in headless `grok -p` remain unverified.

## Consequences

Later installers must keep recognizing the native file and its marker
so uninstall can remove earlier entries. After an upgrade, imported hooks
already use the guard. Until the user reruns install, Grok has no native
LangSpan hooks to run. Doctor reports the missing install.
