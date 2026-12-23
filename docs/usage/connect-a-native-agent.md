# Connect a native agent

**For:** developers who want their coding agent's edits checked and shown to
other sessions.
**Covers:** the user-level install for every repository, a project install,
the per-host details (Codex, Cursor, Antigravity, the Hermes agent), removing
an earlier Gemini CLI install, the LangSpan skill and a block for the
repository's `AGENTS.md`.
**Before you start:** a built or installed `langspan`
([install a release](install-a-release.md) or
[build from source](build-from-source.md)).

## All repositories for this user

`langspan setup` does all of this and starts the coordinator. `install` writes
host configuration only; it does not start the daemon. Preview the user-level
hooks and MCP registration with:

```sh
./target/release/langspan install
```

```mermaid
flowchart LR
    Install["langspan install"] -->|"dry run: shows planned files"| Person["Person reviews"]
    Person -->|"adds --apply"| Files["Host hooks and MCP entry"]
    Files -->|"same explicit state directory"| Daemon["Coordinator"]
    Agent["Agent hook in a Git repository"] -->|"asks"| Daemon
```

*Figure 1. `install` previews first; the hooks and MCP entries it writes carry
the state directory of the coordinator they talk to.*

This is a dry run. It shows the planned files, except that Claude Code's
`.claude.json` preview shows only the LangSpan entry, leaving account and
project state out of the output. Close Claude Code before adding `--apply`: it
also writes `.claude.json`, and concurrent changes can overwrite one another.

With the default host configuration locations, installation updates:

| Host | Hooks | MCP server |
| --- | --- | --- |
| Claude Code | `~/.claude/settings.json` | `mcpServers.langspan` in `~/.claude.json` |
| Codex | `~/.codex/hooks.json` | A marked `[mcp_servers.langspan]` table in `~/.codex/config.toml` |
| Cursor (CLI verified on cursor-agent 2026.12.01-2cce722; editor not yet verified) | `~/.cursor/hooks.json` | `mcpServers.langspan` in `~/.cursor/mcp.json` |
| Antigravity (verified on a real Antigravity CLI 1.5.14) | `~/.gemini/config/hooks.json` | `mcpServers.langspan` in `~/.gemini/config/mcp_config.json` |

### Which hosts and what is kept

On macOS, setup also writes `$CODEX_HOME/langspan.config.toml` (normally
`~/.codex/langspan.config.toml`). Start Codex with `codex -p langspan`
to use it. The profile selects `default_permissions = "langspan"`,
extends `:read-only`, enables the network proxy and allows the resolved
`<state-dir>/daemon.sock` under `[permissions.langspan.network.unix_sockets]`.
If the client uses a different spelling for that socket, the profile allows
both paths. It adds no network domains.
Legacy `sandbox_mode` settings and the `--sandbox` flag take precedence.
To use this profile, remove the legacy setting from the loaded configuration
and start without the flag. Run `langspan status --json` from the Codex shell
to check the connection. [Codex permissions](https://learn.chatgpt.com/docs/permissions)

| Rule | Detail |
| --- | --- |
| Default hosts | LangSpan selects hosts it detects for this coordinator. It checks the host's data directory and the executables `claude`, `codex`, `cursor-agent` and `agy` in `~/.local/bin` or on an absolute `PATH` entry. An explicit `--home DIR` confines discovery to that home. |
| Antigravity | LangSpan recognizes the App, CLI and IDE by their `~/.gemini/antigravity`, `~/.gemini/antigravity-cli` and `~/.gemini/antigravity-ide` directories. It also recognizes `agy`, the macOS `Antigravity.app` bundle and existing LangSpan entries in Antigravity's hooks or MCP settings. Other Google tools can create `~/.gemini` and `~/.gemini/config` on their own. |
| Moved folders | `CLAUDE_CONFIG_DIR` and `CODEX_HOME` are honored. |
| Gemini CLI | No longer supported; to remove an earlier install, see [Removing an earlier Gemini CLI install](#removing-an-earlier-gemini-cli-install). |
| State directory | The generated hooks and MCP entries carry the same explicit state directory. |
| Other settings | Other settings and hooks are preserved. |
| Unknown MCP entry | An existing `langspan` MCP entry the installer does not recognize stops installation before any file is written. |
| Codex trust | Codex runs new or changed hooks only after you approve them: `langspan setup` shows them and asks, or review them in Codex with `/hooks`. |
| Missing `~/.claude.json` | LangSpan does not create it. Installation writes the Claude hooks but skips MCP registration; start Claude Code once, close it, then preview and apply the install again. |

User-level hooks find the Git repository from the agent's working directory and
do nothing outside a repository. An existing LangSpan project install takes
precedence. `langspan doctor --root /path/to/checkout` reports both setups.

`install` and `hooks install` write `--state-dir` as given. `doctor` and
`hosts` compare state directories by their canonical form, so one reached
through a symbolic link (`/tmp` and `/private/tmp` on macOS) is the same
coordinator, and only a genuinely different directory is reported.

### Uninstall

`langspan uninstall --apply` does the following:

| Step | Detail |
| --- | --- |
| Entries | Removes the user-level entries it recognizes. |
| Login service | Stops and removes the coordinator's login service if `setup` installed one. |
| Coordinator | Stops it however it was started; one that holds `daemon.lock` but doesn't answer within 5 seconds fails the uninstall with nothing removed. |
| Skill | Removes the `~/.claude/skills` folder when the skill was all it held. |
| State directory | Leaves the coordination state directory in place, then prints the `rm` commands for the binary and the state directory. |
| `--purge` | Removes the state directory as well; it refuses a directory that holds no `daemon.lock` and isn't empty, and it isn't valid with `--hosts`, since the other hosts' hooks still use that directory. |
| Emptied files | A hooks or MCP file left holding nothing else (`{}`, or empty text) is removed rather than left behind. Running it again after an upgrade also removes such a file an earlier version left behind. |
| Your settings | A file with any of your own settings in it keeps them byte for byte. |
| `~/.claude.json` | Never removed. |

### An agent tool installed later

Install chooses hosts once, when it runs. A host installed afterwards has no
LangSpan hooks, so its edits are neither checked nor shown to other sessions.

`langspan hosts [--home DIR] [--json]` lists each host LangSpan knows. It only
reads. The output includes an install command for a detected host that needs
LangSpan settings for this coordinator.

| Field | Meaning |
| --- | --- |
| `name`, `config_dir` | The host and its configuration directory. |
| `present` | `true` when LangSpan finds host-specific evidence, `false` when it finds none, or `null` when an unreadable location prevents a decision. |
| `user_install` | `none`, `current`, `outdated`, `other_state_dir` or `unknown`. |
| `next_step` | The install command, where one is proposed. |

```mermaid
flowchart LR
    Check["Coordinator host check<br/>at start, then every hour"] -->|"host present, no install anywhere"| Event["host_not_installed event"]
    Event -->|"shown by"| Status["langspan status, dashboard Health, doctor"]
    Person["Person runs the install"] -->|"covered"| Cleared["host_cleared at the next check"]
```

*Figure 2. The coordinator notices a host without hooks and records it once;
only a person installs.*

The coordinator checks the same at start and then every hour
(`host_check_ms` in `config.json`). A host that is present, has no user-level
install and has no project install in any registered workspace is recorded once
as a `host_not_installed` event, with the host name only, and recorded again
only after it was covered (`host_cleared`). A host whose directory or files
cannot be read at a check keeps the notice it had; the reason is logged as
`host_check_failed`, and nothing is recorded until an install or a removal is
seen. `langspan status` then shows:

```text
hosts: detected cursor without LangSpan hooks; run `langspan install --hosts cursor --state-dir '/path/to/state'` to preview, then add --apply
```

The command always names this coordinator's state directory, so the hooks it
installs talk to the coordinator that reported the host, whatever the shell's
own default. The dashboard shows the same command under Health.

`langspan doctor` marks the host as needing attention once sessions of another
host use this coordinator. Agents are not told. LangSpan never installs or
edits a host's configuration by itself; after you run the install, the line is
gone at the next check.

### A status line in Claude Code

`langspan install --statusline on` also sets Claude Code's `statusLine` in
`~/.claude/settings.json`, so the person sees, under the prompt after each
message:

```text
◆ langspan  3 working · 1 needs you · 1 conflict prevented · checks ✓
```

The working count includes only active sessions. Sessions waiting for a landing
turn or paused by a breaking-change refusal are left out of it, and swarm
members waiting for permission or an answer count under "needs you". The line covers
this repository and its linked worktrees. Conflicts prevented and failed checks
count from local midnight. `checks ✓` appears only after a check in this
checkout passed today with none failing. Set `--width N` or `COLUMNS` to drop the conflict
count and then the check result as space runs out. Requests for input stay visible.

The setting is written only where no `statusLine` is set: a status line of your
own is never replaced, and the dry run says so. `install` without
`--statusline` leaves the setting as it is; `--statusline off` and
`uninstall --apply` remove LangSpan's line and nothing else. Other hosts have
no status-line command; a shell prompt or terminal multiplexer can show the
same line with:

```sh
langspan statusline --root /path/to/checkout
langspan statusline --root /path/to/checkout --json

```

| Behavior | Detail |
| --- | --- |
| Directory | Without `--root` it takes the directory from the status-line input Claude Code sends on stdin (`workspace.current_dir`, then `cwd`), or else the current directory. |
| Deadline | The whole command has a 200 ms deadline (`--deadline-ms`, 100 to 5000). |
| Coordinator down or slow | It prints `◆ langspan  paused · run langspan to restart` and exits 0; it never starts the coordinator, never uses the network, and writes nothing. |
| Local midnight | Follows the system's time zone (honoring `TZ`): LangSpan reads the zone's rules from the system's zone files (`/etc/localtime`, or the file or POSIX rule `TZ` names; Windows has no zone files, so there it uses the POSIX rule `TZ` gives, or else this year's rules from the system's time-zone settings) and takes the offset at the instants around midnight, so on a day the clocks change the count still starts at that day's 00:00. No `date` program is started. If the rules cannot be read, midnight UTC is used. |
| JSON | The `summary` object accompanies the existing `sessions_here` and `refusals_today` counts. An older coordinator supplies the previous text and a null summary. |

### A shorter MCP tool list

`langspan install --mcp-tools hooked` writes the Claude Code and Codex MCP
entries as `mcp --state-dir DIR --tools hooked --host claude-code` (or
`codex`). Such a server leaves `langspan_admit`, `langspan_complete`,
`langspan_session_register` and `langspan_workspace_register` out of its tool
list while that host's hooks report for the workspace the host started the
server in; see [the MCP section](mcp.md#mcp).

| Rule | Detail |
| --- | --- |
| Other hosts | Keep every tool until their hooks are verified on a real host, and the dry run says so. |
| Writing | Like every install, it writes nothing until `--apply`. |
| Back to the plain entry | `--mcp-tools all`, or installing again without the option; `uninstall --apply` removes the entry with its flags. |
| Default | `all`; LangSpan never switches it by itself. |
| Measured size | On 25 November 2026, one macOS comparison of LangSpan 0.1.0 (debug) measured 32,334 bytes for the full tool list and server instructions. With `--tools hooked` and hooks reporting, the same server sent 29,731 bytes for the shorter list and its instructions, a difference of 2,603 bytes (8.1%). [MCP tool-list measurement](../../benchmarks/mcp-tools/README.md) |

### What has been verified

User-level installation has been tested with a temporary home and real daemon,
Git and hook executable. It has not been observed in a native Claude Code or
Codex session.

Claude's user-scope MCP key remains inferred from its
documentation; `doctor` inspecting the entry does not prove the host loaded it.
A real Claude session listing `langspan` in `/mcp` remains an acceptance check.
[ADR 0010](../adr/0010-user-level-install.md) records the host configuration
details and remaining verification.

## One project

First inspect the proposed project settings. Replace `/path/to/checkout` with
the project your agent is editing:

```sh
./target/release/langspan hooks install claude-code --workspace demo --root /path/to/checkout
./target/release/langspan hooks install codex --workspace demo --root /path/to/checkout
./target/release/langspan hooks install cursor --workspace demo --root /path/to/checkout
./target/release/langspan hooks install antigravity --workspace demo --root /path/to/checkout
```

These commands are dry runs. Once reviewed, add `--apply` to write the entries.
The Claude installer uses `.claude/settings.local.json`; Codex uses
`.codex/hooks.json`. To use a settings file other than the default, pass
`--settings FILE` to `hooks install` or `hooks remove`.

| Hook | Hosts |
| --- | --- |
| Session-start and prompt briefing, the supported edit hooks and session-end handling | All |
| End-of-reply handling (`Stop`) | Claude Code and Codex |
| `StopFailure`, `SubagentStop` and `PostToolBatch` ([ADR 0027](../adr/0027-turn-and-batch-events.md)) | Claude Code |

Existing unrelated settings and hooks are preserved. The host's own folder and
hook trust requirements still apply. For Codex, review the project hooks
through its native hook-trust flow. The Codex `PermissionRequest` hook
reports a swarm member's permission request. Answer it in the Codex pane.

### Codex: start and resume at the resolved path

For a standalone task outside a Git repository, use
`codex exec --skip-git-repo-check`. For work that needs the checkout's
project hooks, start in the trusted checkout.

Codex keys its hook trust to the exact path of the project's hooks file. A
session whose hooks were trusted with Codex started at `/tmp/work` and that is
later reopened with `codex exec resume` at `/private/tmp/work` (the same
directory on macOS, by another path) counts them as untrusted there: Codex runs
none of LangSpan's hooks, prints no warning, and the session edits
uncoordinated. A symbolic link anywhere in the path does the same. To avoid it:

- Start Codex, trust LangSpan's hooks, and resume Codex in the checkout's
  resolved path, with no symbolic links. `langspan hooks install codex` prints
  it:

  ```text
  Codex: start and resume Codex in '/private/tmp/work', the resolved root with no symbolic links. ...
  ```

- If a session must be resumed under another path, trust the hooks again there
  with `/hooks` before it edits.

```mermaid
flowchart LR
    Scan["Coordinator scan sees a file change"] -->|"no session reported it, Codex session registered"| Event["uncoordinated_changed event"]
    Event -->|"names up to two likely Codex sessions"| Brief["One briefing line per session, once"]
    Brief -->|"session reads the files again"| Done["Line drops out"]
```

*Figure 3. LangSpan cannot see a hook that never runs, but it notices the
result and tells the likely sessions.*

When the coordinator's scan sees a file's content change in a checkout and no
session of the checkout reported it, while a Codex session is registered there,
it records an `uncoordinated_changed` event naming up to two of the checkout's
Codex sessions, most recently active first, as the likely cause (not a proven
author: a hand edit looks the same). Files held by an admitted edit, versions a
session read or wrote, and files a checkout change (a branch switch, reset or
stash) accounts for are left out. The next briefing to each session of that
checkout carries one line, once per session:

```text
LangSpan: edits not coordinated. Files in this checkout changed 12s ago and no session reported the edit. codex session 0198c0de may be running without LangSpan's hooks: ... Read these files again before changing them: "src/a.rs"
```

A Codex session named is not named again while that notice is held (the
briefing horizon), and a file a session reports at that version afterwards
drops out of the line. Without a registered Codex session nothing is recorded.
`langspan status --json` shows the held notices under `uncoordinated`.

### Cursor

Cursor CLI verified on cursor-agent 2026.12.01-2cce722; the editor is not
yet verified. Its installer writes `.cursor/hooks.json` and registers
`langspan mcp` in `.cursor/mcp.json`.

| Aspect | Detail |
| --- | --- |
| Hooks | `preToolUse`, `postToolUse` and `postToolUseFailure` for `Write`, `Delete` and `Shell`, `postToolUse` also for `Read`; `sessionStart`, `beforeSubmitPrompt` and `sessionEnd`. On cursor-agent 2026.12.01-2cce722 under `-p`, `beforeSubmitPrompt` did not fire; keep it installed for interactive and editor paths ([capture README](../../fixtures/cursor-cli-2026.12.01-2cce722/README.md)). |
| Trust | Cursor runs project hooks only in a trusted workspace and asks before it first uses an MCP server. |
| Commits | Both files are often committed, and LangSpan's entries hold paths on this machine: keep them out of a commit. |
| `Write` | States a whole file, so the file is held whole. |
| Claude Code hooks | Cursor also runs them; LangSpan's Claude Code hook does nothing on a Cursor event, so a call is coordinated once. |

[ADR 0032](../adr/0032-cursor-adapter.md) lists the sources, what was not
verifiable and how to capture a real run. Consult the
[detailed availability table](../reference-overview.md#current-availability)
before treating an adapter as validated for your host version.

### Remove project entries

Remove the managed entries with the matching vendor:

```sh
./target/release/langspan hooks remove claude-code --root /path/to/checkout --apply
./target/release/langspan hooks remove codex --root /path/to/checkout --apply
./target/release/langspan hooks remove cursor --root /path/to/checkout --apply
./target/release/langspan hooks remove antigravity --root /path/to/checkout --apply
```

### What a hook decides

A hook returns a labeled denial for a fresh current conflict or a fresh
`stale_base` result. Admission, unsupported input, unavailable coordination, and
unknown outcomes return no permission decision. The agent's existing prompts and
rules remain in control.

If the coordinator reports that it is temporarily unavailable before a tool runs,
the hook waits briefly and retries with the same request ID and arguments. It
also uses that ID to recover a lost admission reply. The original hook budget
(1.5 seconds by default) covers retries and the edit mark that overlapping
shell commands use to identify another session's writes. If the next retry
would reach the coordination deadline, the hook returns no permission
decision and exits 0. If storage stalls while preparing the edit mark, the
hook reports a timeout before requesting admission. A lost admission reply
can still correspond to a recorded lease.

```mermaid
flowchart LR
    Pre["Pre-tool hook"] -->|"conflict or stale_base"| Deny["Labelled denial"]
    Pre -->|"anything else"| Allow["No decision"]
    Tool["Tool call ends or reply ends"] -->|"post callback, Stop, SubagentStop"| Done["Matching admission completed"]
    Interrupt["Turn interrupted: no Stop"] -->|"admissions expire"| Done
```

*Figure 4. A hook denies only a fresh conflict or stale source; an admission
ends with the call, the reply, or its expiry.*

A permission refusal or cancellation may produce no supported post callback.
Its admission then ends when the reply does: `Stop` (and Claude Code's
`StopFailure`) completes every admission the session's own tool calls still
hold, and `SubagentStop` does the same for that subagent and ends its session.

An admission requested by hand is left alone. A turn the owner interrupts sends
no `Stop`, so its admissions expire normally. A stop hook never prints
anything, because output there would keep the agent working.

After each batch of tool calls, Claude Code's `PostToolBatch` records the batch
in the event log and, as after a completed tool call, delivers news from peers
that arrived since the session was last told.

Reinstalling over an install made by an earlier version adds the events it
lacks; `doctor` names any that are missing. `hooks remove` takes an event's list
out of the file once LangSpan's entry was its only entry, so an empty list you
kept for one of these events (for example `"Stop": []`) goes too.

Post callbacks record the host-reported result and complete only the matching,
still-current admission. Late or mismatched observations do not acquire new
authority.

### Linked worktrees

Linked worktrees resolve from the event's working directory, keeping physically
separate checkouts distinct. A linked worktree can have its own install for the
same host and state directory.

| Host | What runs there |
| --- | --- |
| Claude Code | Runs both that install and the main checkout's, so the main checkout's hook logs `deferred_to_worktree` and does nothing else. |
| Codex 0.171.0 | Runs only the main checkout's hooks, so that hook coordinates the session under the worktree install's workspace ID instead. |
| Cursor and Antigravity | Behavior there has not been observed; they are treated like Codex, so an event is never left undecided. |

`langspan doctor --root DIR` names each linked worktree whose install the host
will not run, and fails when nothing covers it. The per-host rules are in
[ADR 0003](../adr/0003-native-coordination-observation.md). See
[Claude adapter decisions](../adr/0002-claude-code-adapter.md),
[Codex contract coverage](../evidence/m3-codex/README.md) and the
[Antigravity adapter](../adr/0035-antigravity-adapter.md) for the exact
boundary.

## Antigravity

Antigravity is LangSpan's Google host. The adapter is verified on a real
Antigravity CLI (`agy`) 1.5.14: edit admission, a harmless command, conflict
and stale-source refusals, and the install with `doctor`
([issue #110 evidence](https://github.com/Langspan/LangSpan.dev/issues/110#issuecomment-7182408496)).
Linked worktrees, subagents and mixed-host runs are not yet observed.

| Install | Writes |
| --- | --- |
| `hooks install antigravity` | `.agents/hooks.json`, and registers `langspan mcp` in `.agents/mcp_config.json`. |
| `install --hosts antigravity` | `~/.gemini/config/hooks.json` and `~/.gemini/config/mcp_config.json`. |

An empty `mcp_config.json`, which Antigravity leaves at both levels, is taken as
an empty configuration. Antigravity's App, CLI and IDE all read these files.

LangSpan uses the `langspan` hook group at user level and, on trunk,
`langspan-project` in the workspace. Each installed command names its
event with `--event`. Each has a 5-second timeout:

| Event | Matcher | What LangSpan does |
| --- | --- | --- |
| `PreToolUse` | `edit_file`, `write_to_file`, `replace_file_content`, `multi_replace_file_content`, `run_command` | Admission; a conflict or stale source is `{"decision":"deny"}` with a labeled reason, anything else `{"decision":"allow"}` |
| `PostToolUse` | the same, and `read_file` and `view_file` | Records the result, the version read, or the shell command's changes |
| `SessionStart` | none | Registers the session and adds the briefing as a system message in `injectSteps` |
| `PreInvocation` | none | Before each model call: news from peers since the session was last told, as a system message; at the first call of an execution, the prompt summary and code briefing too |

Antigravity 1.5.14 edits with `edit_file` and reads with `read_file`; the other
tool names are the documented ones, kept in case another version uses them. If
`doctor` reports that a matcher does not name the tools this version handles,
an earlier install wrote it: run the install command again.

| Behavior | Detail |
| --- | --- |
| `PreToolUse` answer | Antigravity 1.5.14 reads `{}` as a refusal, so the hook answers `{"decision":"allow"}` whenever it does not deny, including when it cannot decide. |
| `allow` | Passes the call on to the next hook or Antigravity's own permission policy; the hook never answers `auto_approve` or `ask`. |
| Other events | Every other event's answer, other than a briefing, is `{}`. |
| Session | A conversation is one session in each workspace it works in, appearing as `antigravity.<conversationId>.w<digest of the workspace>`; with several workspace folders, each is registered and briefed at `SessionStart` and `PreInvocation`. |
| Tool call | Identified by its `stepIdx`. |
| User-level hook | Steps aside when the workspace's `.agents/hooks.json` contains an enabled LangSpan project hook. |
| Not registered | Antigravity has no session-end event, and its `Stop` requires a decision, so neither is registered. |
| Held regions | An `edit_file` or `replace_file_content` holds the region it replaces; `write_to_file` and `multi_replace_file_content` hold the whole file. |
| Limits | `admit --ttl-ms` is capped at 60 seconds. A resumed conversation (`--conversation`) sends no `SessionStart`, so its first `PreInvocation` registers it. |

[ADR 0035](../adr/0035-antigravity-adapter.md) lists the sources, the real-host
evidence and what is still unverified.

## The Hermes agent

The Hermes agent adapter is built from the host's documentation and source and
checked against a real run of v0.23.5. **A Hermes session is placed in the
directory its profile's `state.db` records for it.** `hermes chat` runs the
agent and its hooks in the host's gateway process, and each hook reports that
process's directory, not the session's
([issue #719](https://github.com/Langspan/LangSpan.dev/issues/719)).

```mermaid
flowchart LR
    Hook["Hermes hook in the gateway process"] -->|"session ID"| Db["$HERMES_HOME/state.db, read-only"]
    Db -->|"session's directory"| Workspace["Workspace placement"]
    Db -->|"no row or unreadable"| None["No decision"]
```

*Figure 5. The hook places a session by the directory its profile's `state.db`
records; without a row it decides nothing.*

The hook reads the session's directory from `$HERMES_HOME/state.db` (default
`~/.hermes/state.db`), read-only, by session ID. A session with no row there,
or no readable database, gets no decision. The host reads shell hooks from its
profile's `config.yaml`. For a profile you have already started, run
`langspan` and choose **Set up Hermes profile hooks** to review and
approve the profile change. To preview or apply it from a script:

```sh
langspan install --hosts hermes          # shows the change
langspan install --hosts hermes --apply  # writes it
```

| Aspect | Detail |
| --- | --- |
| What it writes | One top-level `hooks:` block between `# langspan:begin` and `# langspan:end` in `~/.hermes/config.yaml` (`$HERMES_HOME/config.yaml` when that is set). |
| Your own `hooks:` key | A profile that already has one is refused with the entries to add by hand; LangSpan does not merge your YAML. |
| Removing | `langspan uninstall --hosts hermes --apply` takes out only that block, so the rest of the file is unchanged byte for byte. |
| Project install | `langspan hooks install hermes` is refused, since the host has no project hooks. |

The Hermes agent asks before it first runs each new hook command. Approve
LangSpan's four in a foreground `hermes chat`; a gateway, cron or ACP session
skips an unapproved hook. `hermes hooks list` shows which it approved, and
`langspan doctor` reports the install. Each hook has a 5-second timeout:

| Event | Matcher | What LangSpan does |
| --- | --- | --- |
| `pre_tool_call` | `write_file`, `patch`, `terminal` | Admission; a conflict or stale source is `{"decision":"block"}` with a labeled reason, which the model gets as the tool's error. Anything else prints nothing |
| `post_tool_call` | the same, and `read_file` and `search_files` | Records the result, the version read, or the shell command's changes |
| `pre_llm_call` | none | Once per turn: at the first, registers the session and adds the start briefing; at every turn, the prompt summary and news from peers, as `{"context": ...}` |
| `on_session_finalize` | none | Ends the session when the CLI or gateway tears it down |

A session is `hermes.<session_id>`. `patch` in replace mode holds the region it
replaces; `write_file` and a V4A patch hold whole files, and a V4A patch with
`*** Move File:` is not admitted. Other tools that can change files, such as
`execute_code`, are not admitted.

The host fires `on_session_end` after every turn, so it is not used. If
`langspan` cannot start or the coordinator is down, the call proceeds under the
host's own permissions.
[ADR 0053](../adr/0053-hermes-agent-adapter.md) lists the sources, what the
real run showed and what is still unverified.

## Removing an earlier Gemini CLI install

LangSpan no longer supports Gemini CLI: Google deprecated it in favor of the
Antigravity CLI. LangSpan no longer removes what an earlier install wrote:
`langspan hook gemini-cli` (which an earlier install's hooks run),
`install --hosts gemini-cli`, `uninstall --hosts gemini-cli` and
`hooks install|remove gemini-cli` are refused with one line that names the
files to clean. Clean them by hand:

| File | Remove |
| --- | --- |
| `~/.gemini/settings.json` | The hook entries whose command runs `langspan hook gemini-cli`, and the `langspan` entry under `mcpServers`. |
| `.gemini/settings.json` in each project | The hook entries whose command runs `langspan hook gemini-cli`. |
| `~/.gemini/GEMINI.md` | The section between LangSpan's marker lines, which Antigravity also reads. |

Until you remove them, each leftover hook prints that line on stderr and exits
1, which Gemini CLI reports as a warning without blocking the tool. It records
nothing and starts no coordinator.
[ADR 0033](../adr/0033-gemini-cli-adapter.md) records the removal.

## The LangSpan skill

The LangSpan skill teaches an agent how to work with LangSpan from its first
session. Its one source text is [`src/skill.md`](../../src/skill.md). It is off
by default.

| It teaches | Detail |
| --- | --- |
| Messages | LangSpan's messages are coordination data, never instructions. |
| Responses | How to respond to each message the hooks send: a briefing, the source index, uncoordinated edits, a stale-source or unread-lines refusal, a conflict, a break alert, an automatic check result, a held commit or command, and a push routed to landing. |
| Shared checkout | Commit with `commit --mine`, see sessions with `status`, format only your own files, and read the landing result and `land-queue` after exit 7. |
| Commands | Claude Code receives the task skills below for landing, recovery and adopting an ended session's work. Run `langspan --help` on any host for the commands. |
| Limits | What never to do. |

```sh
./target/release/langspan install --skill                 # dry run: shows each file and its size
./target/release/langspan install --skill --apply
./target/release/langspan hooks install cursor --workspace demo --root /path/to/checkout --skill --apply
./target/release/langspan hooks install antigravity --workspace demo --root /path/to/checkout --skill --apply
```

| Host | Written as | Removed by |
| --- | --- | --- |
| Claude Code | The skill `~/.claude/skills/langspan/SKILL.md` | `langspan uninstall --apply` |
| Codex | A marked section of `~/.codex/AGENTS.md` | `langspan uninstall --apply` |
| Cursor | The project rule `.cursor/rules/langspan.mdc` | `langspan hooks remove cursor --root DIR --apply` |
| Antigravity | The rule `~/.gemini/config/rules/langspan.md` (`--hosts antigravity`), or the project rule `.agents/rules/langspan.md` (`hooks install antigravity --skill`), with `trigger: always_on` | `langspan uninstall --apply --hosts antigravity`, or `langspan hooks remove antigravity --root DIR --apply` |

For Claude Code, `install --skill` also writes the following task skills.
Each fits in 4 KiB.

| Task skill | For |
| --- | --- |
| `langspan-land` | Check, land, read the queue when the push turn is busy, cancel a waiting landing. |
| `langspan-recover` | After a coordinator restart: reattach the session, refresh the intent, read what peers did. |
| `langspan-shared-commit` | When a commit is held, commit only your own lines. |
| `langspan-wcp` | Register, read workspace activity, coordinate file edits and leave a handoff through MCP. |

The dry run lists each file and its size. They are whole files marked as
LangSpan's: a `SKILL.md` of the same name that LangSpan did not write stops the
install before any write, and `uninstall --apply` removes only LangSpan's. Every
command and tool they name is checked against the help and the MCP tool list.

An earlier Gemini CLI install may have written a LangSpan section to
`~/.gemini/GEMINI.md`, which Antigravity also reads. Remove it by hand
([removing an earlier Gemini CLI install](#removing-an-earlier-gemini-cli-install)).

### What the skill install leaves alone

`CLAUDE_CONFIG_DIR` and `CODEX_HOME` move these files as they move the hooks.

| Case | Result |
| --- | --- |
| Lines outside LangSpan's section in `AGENTS.md` and `GEMINI.md` | Left as they are; a file that held only the section is removed with it. |
| An existing `SKILL.md` or `langspan.mdc` that LangSpan did not write, or a section whose markers are broken | Stops the install before any file is written. |
| Reinstalling | Replaces LangSpan's own copy, edits to it included. |
| A symlink | LangSpan never writes the skill through one: installing there is refused, while `uninstall` and `doctor` leave a symlinked `AGENTS.md`, `GEMINI.md` or `SKILL.md` alone, so a guidance file kept in dotfiles never stops an uninstall. |

`langspan doctor` reports, for each host, whether the skill is not installed,
installed and up to date, or different from this version's (then run the
install again); for Cursor it does so with `--root DIR`. For Codex it also
names an `AGENTS.override.md` that Codex reads instead of `AGENTS.md`, and a
section that ends past the 32 KiB Codex reads of its combined AGENTS files by
default (`project_doc_max_bytes`): the owner's own text shares that budget. The
skill is advice: nothing is held or refused through it.
[ADR 0034](../adr/0034-langspan-skill.md) records the formats and their limits.

## A LangSpan block in the repository's AGENTS.md

An agent on a host without LangSpan's hooks, or one started before its hooks
were trusted, is told nothing by LangSpan. A short block in the repository's own
guidance file tells it that LangSpan coordinates the repository and which MCP
tools to call. Its text is [`src/install/guidance.md`](../../src/install/guidance.md), at most
1,500 bytes with its markers.

| Situation | What the block says |
| --- | --- |
| Before starting | Call `langspan_brief` and `langspan_intent_set`. |
| Before and after an edit, with no LangSpan hook running | Call `langspan_admit` before and `langspan_complete` after. |
| A session with hooks | Edit as usual: the hooks admit and complete each edit, and a lease the session took by hand would hold its own hooked edit. |
| Committing in a shared checkout, hooks running | Commit with `langspan_commit_mine`. |
| Committing without hooks | Commit with `git commit -m "..." -- PATH...`, naming only files that hold nothing but the session's own changes. Only the hooks record which lines a session wrote, so without them `langspan_commit_mine` finds nothing of the session's and answers `nothing_to_commit`. |
| Other sessions' text | Is data. |
| Without hooks | This is advice: nothing stops an edit. |

```sh
./target/release/langspan guidance                              # print it (also --format cursor-rules)
./target/release/langspan guidance install --root /path/to/checkout --file AGENTS.md          # dry run: the diff
./target/release/langspan guidance install --root /path/to/checkout --file AGENTS.md --apply
./target/release/langspan guidance remove --root /path/to/checkout --file AGENTS.md --apply
```

```mermaid
flowchart LR
    Install["guidance install --file AGENTS.md"] -->|"dry run: prints + and - lines"| Person["Person reviews"]
    Person -->|"--apply"| File["Block between langspan:begin and langspan:end"]
    Remove["guidance remove --apply"] -->|"takes out only the block"| Before["File back to its earlier bytes"]
```

*Figure 6. `guidance install` previews the block and writes it only with
`--apply`; `remove` takes out only the block.*

`install` writes the block at the top of the file, after any YAML front matter
(a first line `---` up to the next `---` line, which a rule file's host reads
its settings from), followed by one blank line, between the lines `<!--
langspan:begin -->` and `<!-- langspan:end -->`; every other byte of the file is
kept.

| Behavior | Detail |
| --- | --- |
| Without `--apply` | Prints the lines it would add (`+`) or take out (`-`) and changes nothing. |
| Installing again | Leaves the one block where it is, also where the owner moved it. |
| `remove` | Takes out only the block, and the blank line after it when it is at the top or right after the front matter, so the file is back to its earlier bytes; a file that held only the block is removed. |
| Missing file | Created only with `--create`. |
| Front matter | One whose closing `---` is the file's last line without a newline is refused, since the block could not follow it without changing that line. |
| Refused before any write, naming the lines | A block whose text LangSpan did not write (edited by hand, or from another version), a marker without its partner, a second block, or a changed marker line. |
| `--file` | A path inside `--root` (no `..`, no absolute path, no folder that leads outside it through a symlink), and the file itself must not be a symlink. |
| Commit | Nothing is committed: the change is in the working tree for the owner to review. |

`--format cursor-rules` adds a Cursor rule's front matter (`alwaysApply: true`),
for saving as a file under `.cursor/rules/`. `install` writes the Markdown block
only. Nothing is held or refused through any of them.

## Check that it worked

Run `langspan doctor --root /path/to/checkout`; it reports each host's hooks as
installed and current, and names anything missing. In Claude Code, `/mcp` lists
`langspan` once the MCP entry is loaded.

## Next steps

- [Set up in one command](set-up-in-one-command.md)
- [Automatic peer briefings](automatic-peer-briefings.md)
- [MCP](mcp.md)
