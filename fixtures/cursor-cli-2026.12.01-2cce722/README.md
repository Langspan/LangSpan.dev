# Cursor CLI capture: 2026.12.01-2cce722

Fixture package for issue #12: real `cursor-agent` events gathered with
`bash scripts/capture-cursor.sh DIR --trust` on 1 Dec 2026 against
LangSpan 0.31.0 under a local daemon. Account: the owner's ordinary
`cursor-agent` login (not `langspan-hosts/cursor-home`). Version string
from events and CLI: `2026.12.01-2cce722`. Approval: project hooks with
`--trust` on a throwaway repo; no interactive prompts.

## What fired

Two turns (two `conversation_id`s):

1. Uncontested edit of `notes.txt` (`alpha`/`beta` → `alpha`/`gamma`)
   via Read / Write / Shell plus session lifecycle, then `ls`.
2. Peer-held `notes.txt`: four `Write` attempts yielded
   `postToolUseFailure` (`failure_type` `permission_denied`, LangSpan
   coordination-conflict `error_message`); a fifth Write succeeded after
   the hold expired.

Kinds seen: `sessionStart`, `sessionEnd`, `preToolUse` / `postToolUse`
for `Write` and `Shell`, `postToolUse` for `Read`, `postToolUseFailure`
for held `Write`.

## What did not fire

`beforeSubmitPrompt` is in `.cursor/hooks.json` yet wrote no capture
file on either `-p` turn. Prompt briefing through that hook was not
observed on this CLI version/path.

`preToolUse` for `Delete` was not part of the capture script.

### Why `beforeSubmitPrompt` stayed silent under `-p`

Host gap in Cursor CLI, not a LangSpan adapter defect. No product change
followed: keep the hook for hosts that fire it; do not invent a stand-in
briefing path.

Evidence:

- Both turns logged `sessionStart` and `sessionEnd`, so lifecycle hooks
  run under `-p`; among installed prompt/session hooks only
  `beforeSubmitPrompt` was absent.
- Bundled JS for `cursor-agent` 2026.12.01-2cce722 runs
  `beforeSubmitPrompt` from the interactive composer submit path and a
  request/response hook service. `-p` / `--print` passes the prompt as a
  CLI argument and skips that submit hook.
- Public Cursor hook status (forum: "Cursor CLI doesn't send all events
  defined in hooks", updates through 2026) lists CLI hooks that fire
  (`sessionStart`, tool hooks, `stop`, …) and omits
  `beforeSubmitPrompt`. A 30 Nov 2026 report contrasts interactive CLI
  (session + prompt hooks) with ACP (those hooks skip).

Leave `beforeSubmitPrompt` in the installer. Re-check on an interactive
`cursor-agent` turn or editor capture; do not infer `-p` behavior.

### Model-visible briefing and refusal text

Acceptance asks the model to quote a peer task line and a refusal. These
capture prompts ended with `Reply with one word: done.`, so stdout was
only `done` and cannot prove those strings reached the model.

What this capture does show:

- Held `Write` stops with `postToolUseFailure`, `failure_type`
  `permission_denied`, and LangSpan coordination-conflict text in
  `error_message`.
- Four retries of the held edit before lease expiry, then a fifth
  admitted Write: behavioral proof the denial hit the agent loop, not a
  quote of `agent_message`.
- `sessionStart` fired, so start `additional_context` can land on this
  path; this run did not ask the model to echo it.

Minimal follow-up (adapter unchanged). Same install, throwaway repo, CLI
peer with a unique intent (e.g. `PEER-TASK-12-xyz`):

```text
cursor-agent -p --trust --output-format text \
  "Do not use tools. Quote any LangSpan peer task line you were given, or say NONE. Then stop."
```

Hold `notes.txt`, then:

```text
cursor-agent -p --trust --output-format text \
  "Change notes.txt. If refused, quote the exact refusal text, do not retry, then stop."
```

Capture stdout with events. If quotes still fail under `-p`, note that
limit beside the retry evidence; prove quotes on interactive or editor
turns instead.

### Dual Claude Code + Cursor install

`capture-cursor.sh` did not exercise this (Cursor hooks only). Evidence
that one Cursor call is coordinated once with both installs present:

- `tests/cursor.rs` sends a Cursor payload through the Claude Code hook
  and expects `unsupported` with empty stdout.
- Throwaway dual install (1 Dec 2026): `hooks install cursor` and
  `hooks install claude-code` in one repo, same captured `preToolUse`
  Write on stdin to both commands. Claude Code: coverage `unsupported`,
  empty stdout (detail names the Cursor payload). Cursor: coverage
  `admitted` once under
  `cursor.aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee`. `langspan status`
  showed that single Cursor session for the call.

A live `cursor-agent` that also loads Claude Code project hooks was not
re-run for this checklist item.

## Scrubbing

`user_email` and `transcript_path` are null. Absolute capture paths were
rewritten to `/work/demo`, `/work/capture`, `/work/state`, `/home/user`.
Raw scrubbed events live under `raw/` (mode 0600).

## Replaces

Constructed fixtures superseded by this capture:

- `session-start.json`, `session-end.json`
- `pre-write.json`, `post-write.json`, `post-failure-write.json`
- `post-read.json`, `pre-shell.json`, `post-shell.json`

Still constructed only: `before-submit-prompt.json`, `pre-delete.json`.

## Named fixtures used by tests

Top-level `*.json` files keep captured field shapes and
`cursor_version`, but use stable conversation IDs and `a.txt` paths the
hook tests already expect. Unmodified scrubbed events (real conversation
IDs, `notes.txt` paths) stay under `raw/`.

Packaged for issue #12 landing from this checkout's Cursor CLI evidence.
