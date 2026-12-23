# ADR 0053: The Hermes agent as a hooked host

**Status:** Removed, 23 December 2026. LangSpan supports Claude Code, Codex,
Grok Build and Antigravity. The adapter, its fixtures and its tests are gone;
the text below is the record of what was built. A hook an earlier version
installed exits 0 with one line on stderr, `langspan uninstall --hosts hermes
--apply` takes LangSpan's block out of the profile, and stored events and
sessions of Hermes still load.

**Status before removal:** Implementation decision, 28 November 2026 (roadmap A5,
[issue #13](https://github.com/Langspan/LangSpan.dev/issues/13)). It changes
row A5 of [ADR 0018](0018-other-hosts-after-launch.md) from "not now" to
planned. The adapter is built from the host's documentation and source, and
was then checked against a real run of v0.23.5, whose events are in
`fixtures/hermes-0.23.5`. [What a real run showed](#what-a-real-run-showed)
says what that run confirmed, what it left unverified, and the one gap it
found: a session is placed by its gateway's directory, not its own.

## Context

The Hermes agent (Nous Research, MIT) runs tools that write files and run
shell commands. Beside Claude Code or Codex in one checkout, its writes
bypass admission, its sessions get no briefing, and its edits are not
recorded. Issue #13 asked for a small Python plugin that relays each event to
`langspan hook hermes`. The source shows a simpler path: the host runs
**shell hooks**, command hooks declared in its profile's `config.yaml`, with
a JSON protocol close to Claude Code's. The adapter is therefore a command
hook like every other host's; no plugin and no Python run inside the host.

### Sources

Read on 28 November 2026 at tag `v0.23.5` of `NousResearch/hermes-agent`:

- `website/docs/user-guide/features/hooks.md`: the shell-hook schema, wire
  protocol, exit code 2, fail-open default, consent model, and the plugin
  hook catalogue whose events shell hooks share.
- `agent/shell_hooks.py`: the payload builder (`_payload_fields`), the
  reply parsers (`_parse_pre_tool_call`, `_parse_pre_llm_call`), the
  `fullmatch` matcher and the allowlist.
- `model_tools.py`: the keyword arguments of `pre_tool_call` and
  `post_tool_call`.
- `agent/turn_context.py`, `agent/conversation_loop.py`,
  `agent/turn_finalizer.py`: those of `pre_llm_call`, `on_session_start`
  and `on_session_end`.
- `tools/file_tools.py`, `tools/terminal_tool.py`, `tools/patch_parser.py`,
  `tools/file_tools_paths.py`: tool names, input fields and the V4A patch
  grammar.

## Decision

### Wire

For every matching hook the host spawns the configured `command` (split
with `shlex`, no shell), writes one JSON object to stdin and reads stdout as
JSON. The object is `hook_event_name`, `tool_name`, `tool_input` (the
tool's arguments, `null` outside tool events), `session_id`, `cwd` (the
host process's directory), `profile` and `extra`, which holds every other
keyword argument of the event.

### Events

| Event | Matcher | Fields read | LangSpan |
|---|---|---|---|
| `pre_tool_call` | `write_file\|patch\|terminal` | `tool_name`, `tool_input`, `session_id`, `cwd`, `extra.tool_call_id` | Admission of a file write or a shell command's literal write set ([ADR 0011](0011-shell-writes.md)). |
| `post_tool_call` | `write_file\|patch\|terminal\|read_file\|search_files` | the same, and `extra.status` | A completed write or command ends its admission; `status` other than `ok` ends it as failed. A completed `read_file` records the version the session saw ([ADR 0005](0005-source-versions-and-stale-writes.md)); `search_files` shows its `path` as where the session looks. |
| `pre_llm_call` | none | `session_id`, `cwd`, `extra.is_first_turn`, `extra.user_message`, `extra.turn_id` | Once per user turn. The first turn registers the session and gets the start briefing; every turn records the prompt's first line (unless `--prompt-summary off`) and gets what changed since. |
| `on_session_finalize` | none | `session_id`, `cwd` | The CLI or gateway tears the session down: its work is withdrawn. |

The host matches with `re.fullmatch`, so the alternations name whole tool
names. Tools read:

- `write_file`: `path`, `content` (the whole file).
- `patch` in replace mode: `path`, `old_string`, `new_string`,
  `replace_all`, admitted as string replacements, like Claude Code's `Edit`.
- `patch` in patch mode: `mode: "patch"` and `patch`, a V4A patch, the
  grammar Codex's `apply_patch` uses. Its `*** Move File: a -> b` has no
  Codex counterpart; a patch holding one is not admitted.
- `terminal`: `command`, `workdir` (where it runs, else `cwd`) and
  `background`.
- `read_file`: `path`. `search_files`: `path`; of its `pattern`, only a
  plain name is read, to say where the index defines it, as for the other
  hosts' searches.

Not used: `on_session_start`, whose return the host ignores and which the
first `pre_llm_call` covers; `on_session_end`, which despite its name fires
after **every turn**, so mapping it to an end would release the session's
work each turn; the subagent, approval, gateway, compaction, kanban and
transform events, which have no LangSpan counterpart.

### Replies

- A refusal is `{"decision":"block","reason":R}` with exit 0. The host
  returns R to the model as the tool's error, so the agent sees LangSpan's
  labeled reason. Exit 2 is never used.
- Context, on `pre_llm_call` only, is `{"context":C}`; the host appends it
  to the turn's user message. At most six peers and 2,400 bytes, the
  briefing limit of the other hosts.
- Every other outcome prints nothing. The host reads an empty reply as no
  directive. The adapter never answers `approve` (in this host that asks a
  person) or `modify`, never rewrites a tool's arguments and never takes a
  tool away.
- Context on a tool event is not sent: the host reads no context field
  there, so a peer's news reaches the session at its next turn, not mid-turn.

### Identity

- The session is `hermes.<session_id>`. The host documents no format for
  its IDs; one outside LangSpan's grammar (1 to 100 of `[A-Za-z0-9._-]`)
  becomes `h` plus 128 bits of its SHA-256, as for Cursor.
- `session_id` is used for every event, because `pre_llm_call` and
  `on_session_finalize` carry no other. Tool events also carry
  `extra.conversation_id`, which survives the host's context compression;
  `session_id` does not. After a compression rotates the ID, the session
  continues in LangSpan as a new one. The earlier one gets no end event:
  its admissions expire with their leases, and LangSpan does not track the
  host's process, as for Cursor.
- The tool call is `extra.tool_call_id`, shared by a call's two events. A
  call without one is not admitted.
- Relative paths resolve against `cwd`. The host anchors them on the task's
  terminal directory. That is the session's directory, which under
  `hermes chat` is not the process directory `cwd` reports: the agent runs
  in the host's gateway process ([What a real run showed](#what-a-real-run-showed)).
  A container, SSH or remote terminal backend is not this checkout, and is
  out of scope.

### Installation

The host's shell hooks are per profile, not per project, so the install is
user-level: `langspan install --hosts hermes` writes the four entries,
running `langspan hook hermes` without `--workspace` and `--root`, and the
workspace comes from each event's directory. It goes through the guarded
writer, dry run by default, into `$HERMES_HOME/config.yaml`
(default `~/.hermes/config.yaml`), as one top-level `hooks:` block between
`# langspan:begin` and `# langspan:end` comment lines, which YAML ignores.
A file whose own `hooks:` key already exists is refused with the entries to
add by hand; LangSpan does not parse or merge the owner's YAML. Removal
takes out only the marked block, so the rest of the file is unchanged byte
for byte. No `fail_closed` is set, and the timeout is 5 seconds. A command
carries no ownership marker, which the host's `shlex` split would pass as
arguments; the block's comment lines mark what is LangSpan's.
`langspan hooks install hermes` is refused, since the host has no project
hooks. Automatic setup and `hosts` exclude Hermes. When its profile
already has a `config.yaml`, the interactive guide offers a separate
**Set up Hermes profile hooks** choice. It previews that profile's file,
asks for approval and uses the same guarded writer as `install --hosts hermes`.

The host asks its user to approve each new `(event, command)` pair on first
use. LangSpan never writes the host's allowlist: approving a hook is the
owner's decision. Until it is approved, a gateway, cron or ACP session skips
the hook with a warning. `doctor` reports the install, and that a Hermes
session is placed by its profile's `state.db`
([issue #719](https://github.com/Langspan/LangSpan.dev/issues/719), below).

### Failure

The host fails open by default: a missing `langspan`, a timeout, a non-zero
exit or unreadable stdout logs a warning and the call proceeds under the
host's own permissions. With the daemon stopped, the hook prints nothing,
writes its one stderr log line and exits 0.

## What a real run showed

Runs of v0.23.5 on 28 November 2026, with a local model and the hooks
`langspan install --hosts hermes --apply` writes, are captured in
`fixtures/hermes-0.23.5` (its README gives the setup) and replayed by
`tests/hermes.rs`. The constructed fixtures stay for the cases the run did
not reach. Observed:

- The payloads are as above: `extra.tool_call_id` on both tool events,
  `extra.status` on `post_tool_call`, and `extra.is_first_turn` on
  `pre_llm_call`. Session IDs are `local-` and 64 hex digits, within the ID
  grammar.
- A `write_file` of a file another session held was refused, and the model
  was given LangSpan's labeled reason as the tool's error and reported who
  held the file. A `patch` after a change the session had not read was
  refused once as stale, and the same patch at the next turn went through.
- The `pre_llm_call` context was appended to the user message the model
  received. `pre_llm_call` fires once per user turn.
- A `post_tool_call` follows a blocked call too, with `status` `blocked`;
  the adapter ends it as failed, which changes nothing.

The gap: `hermes chat` runs the agent, and every hook, in the host's
gateway process, so `cwd` is the gateway's directory. A session started in a
second repository reported the first one's. Such a session is placed in the
wrong workspace, and its relative paths are resolved there. No hook event
carries the session's own directory; the host keeps it per task, and in
its `state.db`. [Issue #719](https://github.com/Langspan/LangSpan.dev/issues/719)
decided how to find it: the hook reads the `cwd` column of the `sessions`
row whose `id` is the event's session ID, from `$HERMES_HOME/state.db`
(default `~/.hermes/state.db`), opened read-only with a 500 ms busy wait. The
event's own `cwd` is never used. A missing file, table, row or empty value
gives no decision, never a guess, so a session that cannot be placed is not
coordinated rather than coordinated in the wrong repository. The column
names come from the issue's reading of the host's source and are tested
against a SQLite file of that shape; a run of a real host against its own
`state.db` is still to do.

Still unverified: the first-use approval prompt (the run used
`--accept-hooks`), `patch` in V4A mode, `search_files`, a session ID
rotated by compression, and a peer that is a real Claude Code session
rather than `langspan admit`.

**Amended 4 December 2026.** Include Hermes under Connect an agent harness with
its user-level install scope. Confine the bounded, read-only lookup of a host
session directory to the Hermes adapter. The lookup has a database fixture.
Verifying it on the real host still requires a two-workspace capture. Revisit if
the database shape changes or the hook supplies the session directory directly.
[Restricted APIs](../engineering-standard.md#organic-engineering)

## Consequences

- The Hermes agent joins the other hosts on one daemon, ID scheme,
  briefing renderer, spool and record. Its adapter code is the envelope
  parser and the reply shape.
- A write is admitted for `write_file`, `patch` and `terminal` only. Other
  tools that can change files, such as `execute_code`, are not.
- Mid-turn context is not delivered: the host has no field for it.
- If the host changes its payload, IDs or reply schema, the adapter fails
  toward no decision, never toward a refusal or an approval.
