# Local coordination threat model

**Scope:** LangSpan as built on `main`, extending [ADR 0001](../adr/0001-local-coordination.md),
[ADR 0002](../adr/0002-claude-code-adapter.md) and
[ADR 0003](../adr/0003-native-coordination-observation.md). Native-host M3
acceptance is pending. LangSpan is a cooperative developer tool, not an
isolation boundary between programs running as the same OS user.

## Index

"Last verified" is the date someone last checked a section against the code
or a real run, and what they checked. "Not recorded" means no such check has
been written down since this index was added.

| Boundary | Section | Last verified |
| --- | --- | --- |
| CLI/MCP JSON → daemon, and the socket peer | [Data and boundaries](#data-and-boundaries), [Caller authority](#caller-authority) | 2026-11-27: protocol versions, against `src/protocol.rs`; `tests/versions_in_docs.rs` holds them. |
| Windows state files and directories | [Windows state files and directories](#windows-state-files-and-directories) | 2026-11-29: the ACL checks and `create_private_file`, by `crates/langspan-windows/src/owner_only.rs` on `windows-2025`; `src/fs/local.rs`'s Windows arm by a cross-target `cargo check` only (issue #757). |
| A Windows client → the coordinator's named pipe | [The Windows named pipe](#the-windows-named-pipe) | 2026-11-29: the owner-only DACL, the first-instance rule, the refused SYSTEM server and the deadline, by `crates/langspan-windows/src/pipe.rs` on `windows-2025` (run 46264923719). No run with a second user account. |
| TypeScript client → daemon, and an embedding host | [The TypeScript client and the embedding API](#the-typescript-client-and-the-embedding-api) | 2026-11-28: the owner-only checks and the timeout against a real coordinator and socket peers, the answer's frame bound against a socket peer, and the request's frame bound and request-ID check in process, by `clients/typescript/test/` (issue #632). |
| Subscriptions, and a browser or tool → the loopback WebSocket | [Subscriptions and the loopback WebSocket](#subscriptions-and-the-loopback-websocket) | 2026-11-28: push, resume, the resync, the connection and subscription limits, the refused address and each handshake check, against a real coordinator over real sockets and TCP, by `tests/subscriptions.rs` and `tests/websocket.rs` (issues #628, #653). No browser run is retained. |
| The conformance suite → an adapter it starts | [The conformance suite and its adapter](#the-conformance-suite-and-its-adapter) | 2026-11-29: the line and vector bounds, the deadline and the kill, against real adapter processes, by `tests/conformance_suite.rs` (issue #631). |
| Persisted store → replay | [Data and boundaries](#data-and-boundaries), [Retention](#retention) | 2026-11-27: schema marker, against `src/store.rs`; the same test holds it. |
| Native host → hooks and installed settings | [Native adapters and installation](#native-adapters-and-installation) to [A linked worktree's own install](#a-linked-worktrees-own-install), [Antigravity](#antigravity) | 2026-11-25: real-host runs of Codex 0.171.0 ([evidence](../evidence/codex-real-host/README.md)) and Antigravity 1.5.14 ([ADR 0035](../adr/0035-antigravity-adapter.md#evidence)), issue #110. 2026-12-01: Cursor CLI on cursor-agent 2026.12.01-2cce722 ([fixtures/cursor-cli-2026.12.01-2cce722](../../fixtures/cursor-cli-2026.12.01-2cce722/README.md)); the editor is not yet verified. |
| Session events, shell commands and Git | [Session events and peer briefings](#session-events-and-peer-briefings) to [Removing an earlier Gemini CLI install](#removing-an-earlier-gemini-cli-install), [Worktrees, processes and passive observations](#worktrees-processes-and-passive-observations) | Not recorded. |
| Another machine | [Cross-machine publication](#cross-machine-publication), [Messages to other machines](#messages-to-other-machines) | 2026-11-25: publication through Git refs, in two-machine run 3 ([evidence](../evidence/two-machine/README.md)). Messages to other machines: not recorded. |
| Programs the coordinator runs | [Checks, combining and landing](#checks-combining-and-landing), [Automatic checks after a session's writes](#automatic-checks-after-a-sessions-writes), [Waking an agent](#waking-an-agent), [Dispatching agents from an issue queue](#dispatching-agents-from-an-issue-queue) | 2026-11-28: time limits, process groups and stopping a running check with the coordinator, by `tests/auto_checks.rs` and `tests/landing.rs` in the full suite (issue #633). 2026-11-29: a wake's command line, worktree, run limit, failures, refused push and handoff by `tests/wake.rs`, and one real Claude Code run ([evidence](../evidence/wake-claude-code/README.md), issue #22). 2026-11-30: dispatch's command line, switch, sign-in check, lock, refused bypass settings and session counting by `tests/dispatch.rs` (issue #883). |
| Enrolled Codex worker → trusted commit writer | [Unattended Codex worker commits (ADR 0062)](#unattended-codex-worker-commits-adr-0062) | 2026-12-03: policy store, sandbox boundary probe, confined per-job socket, and strict ADR 0026 publisher verified with linked-worktree tests and stand-in host scripts (`tests/worker_commit.rs`, `tests/dispatch.rs`, issue #981). Native-host Codex `workspace-write` verification (gates 1–5) pending before rollout. |
| Owner → swarm panes (`tmux`) | [Starting a swarm](#starting-a-swarm) | The owner starts interactive Claude Code with their settings. |
| Notes, messages, index and stored history | [Remembered notes](#remembered-notes) to [Source index](#source-index), [Region admission](#region-admission) to [Retention](#retention) | Not recorded. |
| Browser → dashboard, and desktop notices | [Dashboard](#dashboard), [Desktop notices](#desktop-notices) | 2026-11-28: the token, the refused network address and escaped file names (`tests/dashboard.rs`), and the notifier's 2-second limit (`tests/notify.rs`), in the full suite (issue #633). No browser run is retained. |
| Dashboard → `gh` and GitHub | [Value view data and GitHub through `gh`](#value-view-data-and-github-through-gh) | 2026-11-28: the switch, `no_cli` and `error` from a real dashboard over real TCP (`tests/dashboard_value.rs`); recorded `gh api` pages through the product parser; the runner's output bound and deadline on a real process group (issue #670). No run against GitHub itself is retained. |
| Benchmark driver → agent CLIs | [Coordination benchmark driver](#coordination-benchmark-driver) | Not recorded. |
| GitHub Actions → published releases | [Release pipeline](#release-pipeline), [The install script](#the-install-script), [The npm package](#the-npm-package), [npm publishing](#npm-publishing), [The Claude Code plugin](#the-claude-code-plugin), [CI build cache](#ci-build-cache) | 2026-11-28: checksums and attestations observed on v0.9.0; immutability not yet observed (see the release pipeline). The npm package's digest check, single download and launcher against a local HTTP server, by `packaging/npm/test/` (issue #85). 2026-11-29: the publish workflow is written; no package has been published from it yet. The Claude Code plugin's hooks and MCP server on Claude Code 2.1.332 ([evidence](../evidence/claude-code-plugin/README.md)). |
| Pull request comments → the CLA check | [The CLA check](#the-cla-check) | 2026-11-29: signing, exemptions, the opener check and a refused push, by `scripts/cla.py` against a real bare repository in `tests/cla.rs` (issue #539), which since 2026-12-11 runs its Rust port `gate-checks cla`; the script on pull requests #745 (323 commits, a member's) and #733 (a bot's) as GitHub's API returned them, read-only. The workflow has not run on GitHub yet. |
| Mixed versions | [Mixed versions and `doctor`'s version check](#mixed-versions-and-doctors-version-check) | 2026-11-28: `doctor`'s comparison of the coordinator's and each hook's version, by `tests/binary_versions.rs` in the full suite (issue #633). |

## Data and boundaries

The daemon stores canonical workspace locations, logical session IDs, user-supplied
intent summaries, file keys, typed operation digests, grant/denial receipts,
process-incarnation observations, disk/branch observations and event history.
SQLite and its sidecars live in an owner-only state directory. A different state
directory remains an independent coordination domain. A running daemon stops,
logging why, once its state directory is opened to others, removed or replaced
by another folder at the same path, so it never keeps answering for a folder
that is no longer the private one it opened. The check runs once a second: a
change is served for at most that long.

M3 expands the read boundary. The Git observer reads bounded repository metadata
and file contents to compute digests, including symlink target text without
following the link. Full file contents and native edit bodies are not persisted
or relayed by the coordination engine. Process observation reads same-user Linux
process metadata and boot identity, not command arguments or environment. The
installer can modify the selected project hook settings only after explicit
apply. The engine does not apply a patch, run an agent or execute arbitrary
repository instructions.

| Boundary | Treatment |
| --- | --- |
| Owner running `doctor restore --apply` → working tree and private backup | The command checks the coordinator for file holds, saves each selected working copy and its patch under the state directory, then reverses the saved patch in the working tree. Git checks the patch context and preserves the index. The backup can contain uncommitted source and stays accessible to the local owner. |
| CLI/MCP JSON → daemon | Protocol 10 (versions 3 to 10 answered, each in its own shape; a new wire field adds a named capability, not a version, [ADR 0037](../adr/0037-protocol-capabilities.md)), typed commands, strict internal request fields, bounded frames and durable mutation identity. MCP uses the SDK lifecycle and the same operations. |
| Write check (`check_write`) → workspace files, line journal and index | Any client of the owner-only socket names a registered session, 1 to 8 workspace-relative paths (no `..`, no absolute path) and up to 16 names. The daemon reads at most 16 files of the session's own workspace, each a regular file of at most 512 KiB and never through a symbolic link at its last component, plus their journal entries and one index snapshot. It returns line ranges, signatures, session IDs and ages, never file content, as labeled data in at most 24 KiB; it records nothing. A same-user client learns what `status`, `graph symbol` and the journal already give it. |
| Native host event → hook | Bounded envelope, vendor-specific supported shapes, usable native IDs and a typed semantic input digest. Unknown host fields grant no authority. |
| Supplied paths → filesystem/Git identity | Canonical roots and paths, traversal/escape checks, verified worktree relationships and registered-descendant exclusions. |
| Git subprocess/content → observer | Fixed read-only commands, optional locks and lazy fetching disabled, bounded output/deadline and no interpretation of repository text as instructions. Incomplete scans fail without replacing the previous complete snapshot. A scan over its content bounds is partial and says so; what it left out is never reported as deleted. `git status` (partial scans) and `check run`'s private index run with every configured filter driver switched off and fsmonitor off, so no repository program runs; only the driver names are read from the configuration, never their commands, and a name containing `=` or a newline fails the operation. Submodules are not read into. A checkout change is built by the daemon's own scan; like `observe_disk`, the internal `observe_checkout` command is also accepted from any client of the owner-only socket, so a same-user process can fabricate one. It reaches briefings only, as cleaned and quoted branch names and hexadecimal commit IDs. A checkout run (`observe_checkout_run`, issue #139) is a session's shell hook reporting that its own Git command changed the checkout; any client of the socket can also send one for a registered session, which keeps a checkout change from that session's briefing for up to the run's duration (capped at two hours) plus 60 seconds, ending as long before the report's arrival as the report's finish age says (durations on the daemon's clock, so never after the arrival), and names that session to the others. It cannot hide a change from any other session, and stale refusals are unaffected. Its command line is redacted by the hook and again by the daemon, capped at 256 bytes and refused with control characters, and shown to other sessions only quoted, as data. |
| Process metadata → session evidence | Same-user process incarnation, alive/exited/unknown, explicit time and generation; no effect on admission authority. |
| Persisted JSON → replay and read views | Versioned schema (SQLite schema marker version 4; an earlier build refuses a store it cannot read, [ADR 0038](../adr/0038-store-rollback.md)), validated replay, preserved historical records, one owner and atomic event/receipt or event/snapshot commits. An event that does not parse stops the store opening; a receipt that does not parse is skipped and its request refused on retry ([ADR 0015](../adr/0015-version-tolerance.md)). |
| Hook settings → disk | Dry run first, explicit apply, recognized owned entries only, preservation of unrelated settings and refusal of settings-file symlinks. |
| Daemon → automatic check | Off by default; the owner's own command, set with `check auto`, an owner grant with no MCP tool that the coordinator carries out only while the owner's `config.json` allows owner grants ([caller authority](#caller-authority)), run without a shell in its own process group within its time limit, outside any agent host's sandbox. Its output's redacted, bounded end reaches the event log and the triggering sessions' context as labeled data ([ADR 0030](../adr/0030-automatic-checks-after-write-batches.md)). The comparison with a session's baseline (issue #69) adds no input: it uses test names already parsed and redacted, and the IDs of other sessions in the same workspace that wrote, which are cooperative labels from the owner-only socket, cleaned and capped like every session ID in a briefing. A same-user process that records a false check result or a false write can make a failure read as new or already failing; it cannot change the record, its result or what `land` accepts. |
| Daemon → desktop notifier | Off by default; `osascript` or `notify-send` from the daemon's `PATH`, with a title and a body of at most 200 bytes (workspace, session, paths) as arguments, in its own process group, killed at 2 seconds, on a thread of its own ([Desktop notices](#desktop-notices)). |
| Browser → dashboard (TCP) | Loopback by default, a per-run 256-bit token, a `Host` check against the arrival address, `GET` only, bounded heads and deadlines, read-only through the socket client ([ADR 0013](../adr/0013-dashboard.md)). |

Intent text, filenames, branch names and another participant's identity are data.
LangSpan does not treat them as executable instructions. Relayed conflict context
is labeled as coordination data and capped. No UI or remote publication service
is introduced by M3.

### Caller authority

[ADR 0039](../adr/0039-caller-authority.md) gives every command a class:
coordination, which any client of the socket may send, or owner grant, which
makes the coordinator run a program, read or write a file outside the state
directory, send data off the machine, delete history or change the admission
policy. The coordinator closes a connection whose peer, as the kernel reports
it, is not its own user (`peer_refused` on stderr).

The confined-caller case: an agent whose host sandbox stops it running
programs, writing outside its workspace or reaching the network may still reach
the socket. The coordinator runs outside that sandbox, so an owner grant it
carries out for that caller is a confused deputy. "Any same-user process could
change those files directly" doesn't hold for that caller. "CLI only", where
this model says it, means there is no MCP tool; it is not an access control.

The control (issue #335): the coordinator carries out an owner grant only
while `"owner_grants": true` is in `config.json` in its state directory. It
reads that file again for each owner-grant request, before the request is
queued, so the owner turns the setting on and off without a restart. Otherwise,
and whenever the file can't be read or isn't valid, it answers
`owner_grant_off`, naming what the command does and the setting; nothing is
recorded, so the same request ID works once the owner allows it. The setting
is not on the wire, in a hook or in an MCP tool. Nothing in LangSpan writes it:
`langspan notify` rewrites `config.json` but keeps the other keys as they are.

| Threat | Treatment |
| --- | --- |
| Spoofing | Unchanged: the kernel-reported peer user decides who may connect; the setting decides whether an owner grant runs, whoever sent it. |
| Tampering | A caller that can't write the state directory can't turn the setting on, so it can't change what runs, what leaves the machine, what is deleted or the policy. |
| Repudiation | A refusal records no event or receipt; the coordinator logs `owner_grant_refused` with the request ID on stderr. An owner grant carried out is recorded as before. |
| Information disclosure | The refusal names the state directory's `config.json` path, which a client of the socket already knows. |
| Denial of service | One read of a file of at most 8 KiB per owner-grant request; coordination commands don't read it. |
| Elevation of privilege | A confined same-user caller is limited to coordination until the owner turns the setting on. |

What it doesn't stop: a caller that can write the state directory (it turns
the setting on itself), any same-user process while the owner has left it on,
and the owner's own unconfined processes, which are the owner as far as
LangSpan can tell. Which host sandboxes can reach the socket, and which can
write the state directory, has not been tested with a real sandboxed host run
and is open evidence.

A checkout report's optional finish time uses the local, sleep-inclusive
boot clock. Its claimed send time must have occurred by the daemon's
processing time, and its counted run must fit after boot. The existing
two-hour duration cap, generation, branch and HEAD checks still govern
attribution. A same-user client can misreport its timing, just as it can
misreport the relative age. A checkout attribution is advisory and grants
no write permission.

## The Windows named pipe

[ADR 0055](../adr/0055-windows.md) slice (c): on Windows, the coordinator
listens on `\\.\pipe\langspan-SID-DIGEST` instead of `daemon.sock` (issue
#759). The pipe and both of its ends are built in `langspan-windows`
(`pipe.rs`, `pipe_client.rs`). In the `langspan` crate, `local::pipe_name`
(`src/fs/local.rs`) names the pipe from the canonical state directory, so the
coordinator and every client of one directory find the same name. The
coordinator binds and accepts it in `src/daemon/endpoint.rs`
(`Listener::bind`, `Listener::accept`), which `accept_socket` in
`src/daemon/connection.rs` serves. Clients connect in `src/ipc/client.rs`
(`connect_endpoint`), which `call`, `call_until` and `accepts` use, after
`local::check_endpoint` has found the state directory owner-only. A client
another user runs is refused at accept and logged as `peer_refused`. A
connection that fails before it is connected is logged as `accept_failed`, and
the coordinator carries on.

| Threat | Treatment |
| --- | --- |
| Spoofing (a squatted name) | Pipe names are visible to every local user, so another user can create the name first. The coordinator creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE` and refuses to start when the name is taken. The client reads the server's process ID and refuses a server whose token user it can't confirm as its own, which also covers a protected process it can't read. A test refuses `\\.\pipe\lsass`, served by SYSTEM. |
| Spoofing (another user's client) | Every instance has a protected DACL that grants only the current user and SYSTEM. The coordinator also reads each client's process ID and refuses one whose token user isn't its own, as `peer_is_owner` does on Unix. No run with a second user account is retained; that is slice (e). |
| Tampering | Remote clients are refused (`PIPE_REJECT_REMOTE_CLIENTS`). The frames, their 64 KiB bound and the protocol version are the socket's. |
| Information disclosure | The name shows other local users the owner's SID and 16 hex digits of a digest of the state-directory path; neither is a credential. The client opens the pipe at the identification impersonation level, so the coordinator can learn who it is but can't act as it. A taken name's holder isn't contacted to name it, since that would send a request to an untrusted process. |
| Denial of service | Another user who takes the name first stops the coordinator from starting; it reports the name as taken. The client's connect, reads and writes all stop at the request's deadline: the connect retries a busy pipe only until then, and an overlapped read or write still running then is canceled. |
| Elevation of privilege | Each Win32 call is one documented `unsafe` block in `langspan-windows`; no handle or raw pointer leaves the crate. The process ID check opens the peer with `PROCESS_QUERY_LIMITED_INFORMATION` only. |

A same-user process can stand in for the coordinator, as on Unix. A process
ID read at connect time could be reused if the peer exits and another process
of a different user receives the same ID before the check. The peer's handle
keeps the pipe connected, but not its process alive: a handle passed to
another process before exit leaves the ID free. That race is not closed.

## Windows state files and directories

On Windows the state directory and its files have no mode, so the rule for
`0700` and `0600` is an ACL (issue #757). `src/fs/local.rs` creates each state
directory and file with `langspan-windows`: owned by the current user, with a
protected DACL that grants full control to that user and SYSTEM only. A path
is owner-only only while it still looks like that. Each time a state path is
opened, it is refused when another account owns it, its DACL is missing or not
protected, it has an inherited entry, or it grants any account other than this
user and SYSTEM. Paths are opened without following a final symbolic link or
junction, and a directory or file of the wrong type is refused. These checks
make the same decisions as the Unix ownership and mode checks.

| Threat | Treatment |
| --- | --- |
| Spoofing | A state directory or file another account created or owns is refused, as a wrong `uid` is on Unix. |
| Tampering | Another local user gets no access through the DACL. A file created by an ordinary `std::fs` call inside a state directory inherits its entries marked inherited, so it is refused, not trusted. A link or junction at a state path is opened itself and fails the type check. |
| Information disclosure | SYSTEM keeps full control, as root does on Unix; administrators can take ownership. Neither is a boundary LangSpan can enforce. |
| Elevation of privilege | Each Win32 call is one documented `unsafe` block in `langspan-windows`; the `langspan` crate stays `unsafe`-free. |

`daemon.log` has no owner-only append mode on Windows, so it is opened
owner-only and positioned at its end; the coordinator is its only writer. The
coordinator's endpoint is the named pipe above, so a state directory has no
path-length limit there. The coordinator's check that its state directory is
still the one it started with compares a volume serial number and file index
in place of a device and inode (`src/fs/identity.rs`, `langspan-windows`
`file_id.rs`). Admission's refusal of a hard-linked file reads the link count
the same way. The `langspan` crate builds for Windows (issue #759), but its
tests don't yet run there, so no Windows run has exercised these checks in
`src/fs/local.rs`. The helpers they call are tested on `windows-2025`.

## STRIDE assessment

| Concern | Concrete behavior and remaining boundary |
| --- | --- |
| Spoofing | State directory `0700`, socket/database/lock `0600`, effective-user ownership checks and exclusive lifetime lock. Clients refuse a `daemon.sock` that is not an owner-only socket of the current user. The daemon binds the socket as `daemon.bind`, makes it `0600`, then renames it to `daemon.sock`, so that name never exists with the umask's wider mode and a client that arrives early finds no socket (a retryable "coordination unavailable") instead of tripping the refusal (issue #205). Native session/tool IDs and host process names are cooperative identifiers, not authenticated identities. A process token distinguishes a PID incarnation, not the truth of an agent's claims. |
| Tampering | Strict core commands, bounded paths/IDs/digests, canonical scope and immutable original-command receipts. Tool-input changes under the same request ID fail. Post scope/input mismatches cannot complete a lease. Same-user programs can still alter files or storage; corrupted history fails instead of silently resetting. |
| Repudiation | Ordered events and durable original outcomes retain retry, generation and observation evidence. A denial is its receipt and one `write_refused` event (kind, at most 8 paths, the peer it names), written with its receipt, so a retry of the same request adds no second one; a held commit's event is reported by the hook. Disk observations are unattributed and any related operation IDs are unverified correlation. This is not a signed or tamper-proof audit log. |
| Information disclosure | Local owner-only storage; no telemetry or remote coordination layer. Shared clients can read paths, intent text, process IDs, digests and branch identities in that domain. Git stderr is not relayed verbatim because it can contain repository-controlled private values. Native edit bodies and process arguments/environment are not stored or forwarded. |
| Denial of service | 64 KiB IPC frames, bounded clients/queue and deadlines; 8 MiB hook envelopes; 4 MiB Codex patches and 64 paths. One bounded background Git worker isolates scan I/O from request ownership. Event/changes pages are byte-bounded. An MCP tool result carries its answer twice, once re-escaped as JSON text, so a 48 KiB page of quotation marks and backslashes needs about three times its bytes: the adapter encodes every tool's whole result and holds it to 512 bytes short of one 64 KiB frame, cutting a page of events, changes, status records, the status view or a recap to what fits (with a note naming the cursor for the rest) and replacing any other oversized result with a `reply_too_large` error that keeps the operation's `exit_code` and outcome. Large status, disk exhaustion, retained history growth and hostile same-user processes remain limitations. |
| Elevation of privilege | LangSpan never answers `allow` (except Antigravity's pass-through `{"decision":"allow"}` on `PreToolUse`, which leaves Antigravity's own policy in charge; see [Antigravity](#antigravity)), changes host permissions, applies code or grants OS access. Git observation does not mutate the index or working tree. Installer writes are explicit and scoped. Admission controls cooperative coordination, not filesystem writes. |

## Native adapters and installation

Claude Code covers `Edit`/`Write`; Codex covers canonical `apply_patch` additions,
updates, deletions and moves. A move claims source and destination in one set.
Both hosts' `Bash` calls are covered partly, as described under "Shell
commands" below. Shell wrappers around `apply_patch`, remote-environment selectors, unknown directives, unsupported
paths and Codex subagent envelopes receive no coordination decision. Missing or
unrecognized post results remain unknown. Real Codex host acceptance is not
inferred from the source-derived fixtures.

Only a newly returned conflict creates a JSON denial. Failures and unknown states
produce no permission decision, leaving the native host's ordinary controls in
place. LangSpan's own malformed-input, path, socket and state checks still reject
its operation; a failed coordination check does not become an `allow` result.
A replayed historical conflict is not reported as a freshly established holder.

One absolute deadline bounds stdin, workspace resolution and daemon calls
(1.5 seconds by default; installed host timeout 5 seconds). A permission prompt
or native refusal can hold an admission until its TTL (30 seconds by default,
maximum 60 seconds). Missing post callbacks do not cause implicit renewal. A
later callback may be expired or invalidated; it does not prove when the actual
write occurred. Optional liveness recording cannot suppress the main lifecycle.

The installer recognizes a stable `langspan-managed` marker plus the exact
expected generated command shape. That supports executable relocation without
duplicate hooks. The narrow legacy Claude format remains recognized; unrelated
commands remain user-owned. Reads use no-follow opens and bounded settings data;
writes preserve existing mode, use a new temporary file and atomic replacement,
and re-check that the destination is not a symlink. A pre-existing temporary
entry is never treated as the installer's own cleanup target. Same-user races
are not a claimed isolation boundary.

Host trust is still separate: writing configuration is not evidence that the
host loaded it. Historical Claude behavior is recorded in the
[M2 evidence](../evidence/m2-claude-code/README.md); current Codex source and
host-probe limits are in the [M3 evidence](../evidence/m3-codex/README.md).
With the daemon unavailable, failure evidence remains best-effort stderr or
host retention. There is no durable local failure spool or complete operation
denominator in M3.

## Cursor adapter

[ADR 0032](../adr/0032-cursor-adapter.md). Cursor CLI verified on cursor-agent 2026.12.01-2cce722; the editor is not yet verified. The new boundaries are three:

- Cursor's event JSON on the hook's stdin;
- the command string Cursor runs through a shell, with that JSON appended as a heredoc;
- the `.cursor/hooks.json` and `.cursor/mcp.json` files LangSpan writes (project) and `~/.cursor/hooks.json` and `~/.cursor/mcp.json` (user).

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: another program's event, or another host's, is taken for a Cursor session | Identity comes only from `conversation_id`/`session_id` and `tool_use_id`, as `cursor.<id>`. An ID outside the grammar becomes a digest. A subagent call becomes its own session under its parent. The Claude Code adapter refuses any payload carrying `cursor_version`, so Cursor running Claude Code's hooks never coordinates one call under two identities. | Any local process that can run the hook command can claim a Cursor session. That is the same as for the other hosts, since the hook is not an authentication boundary. |
| **Tampering**: event text runs as shell code | Cursor CLI 2026.11.22 appends the event to the command as a heredoc. LangSpan's command therefore has no trailing comment: its marker is a leading `LANGSPAN_MANAGED=…` assignment, and every argument is single-quoted. A test runs the installed command that way under `sh`, `bash` and `zsh` with `$(touch …)` in a Write's content, and checks that the event is read as data. | The transport comes from the CLI's source. A Cursor version that builds the command differently has not been seen. The editor's transport is not known. |
| **Tampering**: the install damages the user's Cursor configuration | The same guarded writer as the other hosts: dry run first, every file planned before any write, a concurrent change never overwritten, mode kept, new files `0600`, symlinks refused, 1 MiB bound. Only entries with LangSpan's exact marked shape are replaced or removed. `version`, which Cursor requires, is added only if missing and never removed. | A hand-written entry in LangSpan's exact shape is treated as LangSpan's. |
| **Repudiation** | Each run writes one structured line to stderr with its coverage. Cursor keeps hook runs in its Hooks output channel. `doctor` reports what is installed. | Where Cursor keeps stderr is not documented. |
| **Information disclosure** | Fields that are read and never kept: `user_email`, `transcript_path`, `model`, a Write's `content` and a Shell's output. The prompt is used only as for the other hosts: a redacted first line if shared, and names for a local index lookup. A reply carries only the denial reason or briefing, both labeled as data and capped, and the briefing under Cursor's 10,000-character limit. | Project `.cursor/*.json` files are often committed, and LangSpan's entries hold this machine's executable and state-directory paths. The installer says so; it does not edit `.git/info/exclude`. `LANGSPAN_CAPTURE_DIR`, opt-in, saves raw events, which include the email and paths, as `0600` files. |
| **Denial of service**: LangSpan blocks Cursor's work | No `failClosed`, so a crash or timeout lets the action proceed. Every non-decision is an empty reply, which Cursor treats as a failed hook that does not block. Only documented fields are sent, because Cursor blocks a permission hook on a reply it cannot read. 5 s host timeout, 1.5 s own budget. | Each empty reply is logged by Cursor as a failed hook. A Cursor version that starts blocking on empty replies would block every covered call. The capture must confirm that it does not. |
| **Elevation of privilege** | The adapter never answers `allow`, which Cursor would merge as an approval, and never exits 2. Cursor's workspace trust, MCP approval and command permissions are not written or weakened. | Installing hooks is the owner's grant of a command that runs on every covered Cursor call. It is shown before it is written. |

## User-level install

`langspan install` writes to each host's user configuration
([ADR 0010](../adr/0010-user-level-install.md)): `~/.claude/settings.json`,
`~/.claude.json`, `~/.codex/hooks.json` and `~/.codex/config.toml`. This is a
wider boundary than a project install. A hook written there runs for every
repository the user opens, and `~/.claude.json` also holds the host's account
and per-project trust state.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: an entry that looks like LangSpan's is treated as LangSpan's, or the reverse | Hooks carry a user-level marker distinct from the project marker and must match the exact generated shape. The JSON MCP entry is LangSpan's only in its exact shape; the TOML table only between LangSpan's marker lines. A `langspan` server LangSpan did not write stops `install` with nothing written and is never removed. | Someone who hand-writes the exact generated shape has written LangSpan's entry, and `uninstall` will remove it. |
| **Tampering**: the install damages or loses the user's configuration | Dry run by default; every file planned and every refusal raised before any write; JSON key order kept; TOML edited only inside LangSpan's lines; symlinked or non-regular files refused; 1 MiB bound; atomic replace keeping the file's mode, new files `0600`, new directories `0700`. `~/.claude.json` is never created. Just before each rename the file is read again and compared with the bytes the plan was made from; a change made meanwhile (Claude Code rewrites `~/.claude.json` often) is kept and planned against once more, and a second change refuses with nothing written. `uninstall` removes a file only when nothing but LangSpan's entries was in it (`{}`, empty text, or Cursor's bare `version: 1`), never `~/.claude.json`, and only while the file still holds the bytes the plan was made from, with the same replan and refusal. | A file the owner kept holding only `{}` or Cursor's bare `version` is removed by `uninstall`; it configured nothing. The moment between that last read and the rename (or removal) remains: with no lock the hosts honor it can be made short, not closed. Same-user races are not an isolation boundary. |
| **Tampering**: repository text switches coordination off | A LangSpan-shaped project hook in a repository makes the user-level hook defer to it. | A committed `.claude/settings.json` can opt a repository out of user-level coordination. The deferred-to hook still runs only if the host trusts the repository. Repository text is read only to look for that marker, never executed or relayed. |
| **Repudiation**: what was installed is unclear later | The dry run prints each file in full; `doctor` reports what is installed for each host, the executable and the state directory. | No install log is kept beyond the files themselves. |
| **Information disclosure** | Nothing is read from the configuration files beyond the keys LangSpan owns and the shape checks; no credential, token or account field is read, logged or printed except as part of a settings file the user asked to see in a dry run. For `~/.claude.json`, which holds the host's account and project state, the dry run shows only LangSpan's entry. The MCP entry carries only the executable path and state directory. | A dry run prints the whole planned `settings.json`, `hooks.json` and `config.toml`, including any value the user keeps in them (for example an `env` block), to the terminal that ran it, as the project install already does. |
| **Denial of service**: a broken user-level hook affects every repository | The hook keeps the project form's budget, gives no decision on any failure, exits 0, and prints nothing outside a Git repository or when a project install covers the repository. | A missing executable makes the host report a failed hook on every event until `uninstall` or a reinstall; `doctor` names it and the command to run again. Under Homebrew the entries name the `opt` link rather than the versioned keg, so `brew upgrade` does not cause this; that link is resolved on every run, and anyone who can change it can already replace the binary in the same Homebrew prefix. |
| **Elevation of privilege** | No permission, trust or approval setting of either host is written or weakened. Codex still requires its own review of the new hook; Claude Code's own permission flow still governs every tool call. The hook never answers `allow`. | Installing a user-level hook is the owner's grant of a command that runs on every session; it is shown before it is written. |

## Setup, the login service and the on-demand start

`langspan setup` ([ADR 0040](../adr/0040-one-command-setup.md)) runs the
user-level install with the skill, writes a per-user login service (a
LaunchAgent on macOS, a `systemd --user` unit on Linux) and runs the service
manager. A hook or `langspan mcp` that finds no coordinator starts one as a
child process. These are new boundaries: a file the service manager executes
at every login, external commands (`launchctl`, `systemctl`), and a
long-running process started from a host's hook.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: a service file that is not LangSpan's is taken for one, so it is replaced, removed or trusted as covering a state directory | LangSpan's file carries a marker line and is recognized only with it. A file at the path without it stops setup with nothing written, and `uninstall` leaves it in place. | A hand-written file with the marker is treated as LangSpan's, as with hook entries. |
| **Tampering**: the service runs something other than the installed binary | The file names the absolute binary `install` resolves (the Homebrew `opt` link under Homebrew) and the absolute state directory; the unit refuses paths that systemd would split or expand (whitespace, quotes, `\`, `%`, `$`); the plist escapes XML markup. The file is written owner-only (`0600`) with an atomic rename, and shown in full before it is written. | Anyone who can write the user's `~/.config/systemd/user` or `~/Library/LaunchAgents`, or the binary, can already run code as the user. |
| **Tampering**: two hooks start two coordinators for one state directory | The daemon's own `daemon.lock` stops a second one before it touches the socket. A caller starts a process only under `autostart.lock`, after checking again, and not within 30 seconds of a recorded start. Tested with two concurrent real hooks (`tests/setup.rs`). | None known. |
| **Repudiation**: a coordinator runs and nobody knows who started it | The caller logs `coordinator_started` with the process ID to its stderr, and a line naming itself to `daemon.log`; the service manager's own logs record a service start. | `daemon.log` is plain text in the owner-only state directory, not tamper-evident. |
| **Information disclosure**: the coordinator inherits a host's secrets | The on-demand start clears the environment and keeps an allow-list (`HOME`, `PATH`, locale, `XDG_*`, `SSH_AUTH_SOCK`, `GIT_SSH*`, desktop session variables, `LANGSPAN_STATE_DIR`, and the host configuration directories `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, which name directories, not secrets); API keys and tokens in the host's environment are dropped. The login service file names only `PATH` and those three host directories from setup's environment. Setup reads no host credential or sign-in file: it reads only the files `install` reads, with the same key-level rules. `daemon.log` is created `0600` inside the `0700` state directory. | `SSH_AUTH_SOCK` lets the coordinator use the user's SSH agent, which remote publication already needs. |
| **Denial of service**: starting the coordinator holds a hook past its budget, or a failing coordinator is restarted from every hook | A hook spends at most half of its remaining budget, including the lock wait, then answers as before; `langspan mcp` waits at most 2 seconds. A start within the last 30 seconds is not repeated. The started process has standard input and output on `/dev/null`, so the host never waits on it. Every `launchctl` and `systemctl` call is bounded to 10 seconds. | A coordinator that crashes at start is tried again every 30 seconds by hooks, or every 5 seconds (systemd) or 10 (launchd) by the service, each adding to `daemon.log`. The on-demand start moves a log over 8 MiB aside; the service's log is not rotated. |
| **Elevation of privilege** | The service is per user (`gui/UID`, `systemd --user`), never system-wide, and no `sudo` is run. `--home` installs no service, so a spare home cannot change the login user's manager. `LANGSPAN_AUTOSTART=off` turns the on-demand start off. | A user-level hook already runs code on every session; the on-demand start makes that code also leave a process running. |

The guided connection check keeps three owner-only files per host and checkout.
They hold the setup attempt and prior session IDs (bounded to 1 MiB), the
latest fresh start hook, and its successful MCP briefing receipt. An attempt
number binds receipts to the configuration that was approved. A failed read
or missing receipt leaves the corresponding check pending. Anyone who can
write the owner's state directory can forge a receipt. These records help
the owner diagnose installation and grant no permissions.

## Uninstall: stopping the coordinator and `--purge`

`langspan uninstall --apply` asks the coordinator on its socket for its process
id and sends that process SIGTERM. `--purge` removes the state directory. Both
act on something outside the files `install` wrote.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: the reported process id names a process other than the coordinator, because something else answers on the socket or the coordinator exited and its id was reused | The client connects only to a socket that is owner-only in an owner-only state directory, so only the same user can answer there. Just before the signal, `uninstall` tries `daemon.lock`, which a running coordinator holds for its whole life; if the lock is free no coordinator runs, the id may be reused, and no signal is sent (`tests/user_install.rs`, `uninstall_signals_no_process_when_no_coordinator_holds_the_lock`). The kernel delivers the signal only to the user's own processes. | The moment between the lock check and the signal remains; a coordinator that exits in it and has its id reused at once lets SIGTERM reach another of the user's processes. A same-user process that holds the lock and answers on the socket can name any of the user's processes, which that user could already signal. |
| **Tampering**: `--purge` removes a directory that isn't LangSpan's | Dry run by default, naming the directory. It removes only a real directory, not a symbolic link, that holds `daemon.lock` or is empty; any other refuses with nothing removed. It is refused with `--hosts`, since the remaining hosts' hooks still use the directory. | A directory holding a `daemon.lock` of the user's own making is treated as LangSpan's. |
| **Repudiation** | Each step prints what it did: the coordinator stopped, the directory removed, and the `rm` commands for what is left. | No log is kept; `daemon.log` goes with a purged directory. |
| **Information disclosure** | Nothing is read beyond the process id and the directory's listing. | None known. |
| **Denial of service**: uninstall waits on a coordinator that won't stop | The wait is bounded to 5 seconds and ends when the coordinator frees `daemon.lock`, which happens only as its process ends; at the deadline the error names the process id and `kill`, and `--purge` removes nothing (`src/ipc/autostart.rs`, `the_wait_for_the_coordinator_to_stop_ends_in_an_error_at_its_deadline`). |
| **Tampering**: `--purge` removes the state directory of a coordinator that runs but does not answer, because it is still starting or its socket's queue is full | Uninstall decides whether a coordinator runs from `daemon.lock`, which a coordinator takes before it binds its socket, not from whether the socket answers. While the lock is held it waits, within the same 5 seconds, for the coordinator to answer; a coordinator that never does fails the uninstall with nothing removed, and one that frees the lock meanwhile has stopped (`tests/user_install.rs`, `uninstall_refuses_to_purge_while_a_silent_coordinator_holds_the_lock`, `uninstall_purges_once_a_silent_coordinator_frees_the_lock`). A dry run reports such a coordinator as one it would stop. | None known. |
| **Tampering**: an automatic check outlives the coordinator that enforces its time limit | The coordinator catches SIGTERM, SIGINT and SIGHUP and stops through the same path as any other stop, which ends each running check's process group first (`tests/auto_checks.rs`, `a_daemon_stopped_by_a_signal_stops_its_running_automatic_check`). | SIGKILL can't be caught: a coordinator killed that way leaves a running check to end by itself. | A hook that starts a coordinator meanwhile starts a new one; uninstall removes the hooks first, so only a session already running can do this. |
| **Elevation of privilege** | No `sudo`, no signal to another user's process. | None known. |

## Host detection

`langspan hosts`, `doctor` and the daemon's hourly host check (roadmap A7,
[ADR 0018](../adr/0018-other-hosts-after-launch.md)) read each host's
configuration directory entry and LangSpan's own entries in its hook and MCP
files. The daemon now reads files in the user's home, which it did not before,
and records what it finds in the local store.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: an entry that looks like LangSpan's is taken for an install | The same exact-shape recognition as `install` and `doctor`. | A hand-written entry of the generated shape counts as an install, as it does for `uninstall`. |
| **Tampering**: detection changes a host's configuration | Detection has no write path: it uses the read functions of `install` only (1 MiB bound, no symlinks or special files). A test compares every file under the home before and after `hosts`, the daemon's checks and `doctor`. | None known. |
| **Tampering**: a client records a false host | `observe_hosts` takes at most 16 names of 1–32 lower-case letters and hyphens; anything else is refused with nothing recorded. | Any same-user client can send it, as with every other observation; the next check replaces it. |
| **Repudiation** | Each change of a host's state is an event (`host_not_installed`, `host_cleared`) with the daemon's time. | Who installed a host later is not known. |
| **Information disclosure** | Only the host's name is stored; no path, setting or file content leaves the check. Agents are not told: the line is for the owner's `status`, dashboard and `doctor`. | `hosts --json` prints the configuration directory paths to the terminal that ran it. |
| **Denial of service** | One bounded check per interval (default one hour, at least 100 ms) in its own thread; unreadable directories are `unknown`, never absent, and a held host that is `unknown` keeps its notice rather than being cleared. A failed check or inspection is logged once per new failure. | A host directory on a hung network filesystem can stall that thread; it does not block the state owner or a hook. |
| **Elevation of privilege** | LangSpan never installs, upgrades or edits a host by itself; the note only names the command for the owner to run, with this coordinator's state directory single-quoted for the shell. | None. |

## The status line

`langspan statusline` (roadmap H2, [ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md))
adds three boundaries: Claude Code's status-line input on stdin, the
system's time-zone file for the local offset (the file `TZ` or
`/etc/localtime` names, at most 256 KiB, parsed as TZif with bounds-checked
counts; anything else gives no offset and midnight UTC is used), and a `statusLine` entry in the user's `~/.claude/settings.json`. The coordinator gains a read (`status_line`, whose root of at most
4096 bytes it resolves through links before matching, as it does a
registered root; the answer holds counts, never the resolved path) and
one reported event (`record_refusal`, a held commit).

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: a same-user process reports refusals that did not happen | `record_refusal` accepts only `commit_held`, `landing_held` (a landing held while the integration branch is red, issue #739) and `rename_held` (a rename held once, issue #810), for a registered session, with valid relative paths; the other kinds are recorded only by the admission that refuses them. Only `rename_held` carries `renamed`, and it must: 1 to 8 names, each 1 to 128 bytes without control characters, in valid relative paths. | Any client of the owner-only socket can inflate the held-commit, held-landing and held-rename counts, as it can already fabricate other cooperative observations. The count is for a person's glance, not a gate or a figure of saving. |
| **Tampering**: host input chooses what is counted, or the install damages settings | Stdin is read only when not a terminal and `--root` is absent, within the deadline and the hooks' 8 MiB bound, and ignored beyond 64 KiB; parsed as JSON for `workspace.current_dir` and `cwd` only (at most 4096 bytes each); the directory only selects which registered workspace's counts are shown. The `statusLine` is written by the installer's guarded writer only where none is set, with a marked command whose arguments are single-quoted; another is never replaced or removed. | A hand-written `statusLine` ending in LangSpan's marker is treated as LangSpan's and removed by `uninstall`. |
| **Repudiation** | Each refusal is an ordered event with its session, kind and time; a retried request is answered from its receipt and adds none. | The held-commit report can fail (the coordinator down); the hold still happens and the hook's diagnostic says the refusal was not recorded. |
| **Information disclosure**: the line shows another session's work | The line and `--json` carry counts and the workspace ID only, never a path, a session's task or a peer ID. Nothing is printed to the model: Claude Code shows the status line to the person only. Other stdin fields (transcript path, model, cost) are not read. | Anyone who can run the command as the owner sees the counts of every registered workspace by naming its directory, as `status` already shows. |
| **Denial of service**: the line slows the host | One socket call; the whole command is bounded by its deadline (200 ms, 100 to 5000); the zone file is read once, with no child process. On any failure it prints the unavailable line and exits 0. It never starts the coordinator or uses the network. The daemon answers from memory, keeping at most 1024 refusals from the last 48 hours. | Claude Code runs the command after each message; one small file read and one call each time. |
| **Elevation of privilege** | The command writes nothing to the state directory and records nothing; it grants no admission and changes no permission. | Installing the status line is the owner's grant of a command run after each message; it is shown before it is written. |

## Desktop notices

`langspan notify` (roadmap H3, [ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md))
adds one boundary: the daemon starts the platform's notifier (`osascript` or
`notify-send`, found on its `PATH`) as a child process, with text built from
recorded events. It is off by default.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: another program answers to the notifier's name | Only an absolute directory of the daemon's own `PATH` is searched, for a regular executable file; relative entries are skipped. | Whoever controls the owner's `PATH` can already run any program as the owner. A same-user socket client can cause notices by fabricating refusals or handoffs, as it can fabricate other cooperative records; the limits bound how many are shown. |
| **Tampering**: a path, workspace name or session ID changes what runs | Title and body are passed as arguments, never interpolated into AppleScript (`on run argv`) or a shell; `--` precedes them for `notify-send`, and the title comes first. Control characters are replaced. | `notify-send` servers may render simple markup in a body, so a file name holding tags can change how a notice looks, not what runs. |
| **Repudiation** | Each notice sent or dropped is a log line with its kind and reason. No event is recorded. | The log is stderr and is kept only as long as whoever started the daemon keeps it. |
| **Information disclosure**: a notice shows work on screen | Off unless the owner switches it on. The body names a directory name, short session IDs and at most three paths in 200 bytes; never a prompt, a message's or handoff's text, check output or file content. Nothing reaches the model and nothing leaves the machine. | Paths appear on the desktop and, depending on the system, in its notification history, where anyone at the screen can read them. |
| **Denial of service**: notices slow coordination | Notices are raised after commit and handed to a dedicated thread through a queue of 16 with `try_send`; nothing waits for a notifier, which is killed with its process group at 2 seconds. At most one notice of a kind per 5 minutes and 10 an hour. | A notifier that always hangs holds the thread 2 seconds per notice, within the limits; dropped notices are logged. |
| **Elevation of privilege** | The notifier runs as the owner with null stdio and the daemon's environment; it grants no admission and changes no state. `notify on|off` writes only `config.json`, owner-only, through a rename, refusing a file others can read. | Switching notices on is the owner's grant to run the notifier the daemon finds. |

## The LangSpan skill

`langspan install --skill` writes agent guidance where each host reads it on
every session ([ADR 0034](../adr/0034-langspan-skill.md)):
`~/.claude/skills/langspan/SKILL.md`, a section of `~/.codex/AGENTS.md`,
Antigravity's rule file, and, with `hooks install cursor --skill`, the project
rule `.cursor/rules/langspan.mdc`. A section an earlier Gemini CLI install
wrote to `~/.gemini/GEMINI.md` is left for the owner to remove by hand. This text reaches the model directly, so it
is an installed configuration that shapes what agents do.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: a file that looks like LangSpan's skill is treated as LangSpan's, or the reverse | A whole file is LangSpan's only with its `langspan-managed:skill:v1` mark; a section only between its begin and end lines. A file of the same name without the mark stops the install with nothing written, and is never removed. | Someone who writes the mark into a file of that name has written LangSpan's file; reinstall replaces it and uninstall removes it. |
| **Tampering**: the install damages the owner's `AGENTS.md` or `GEMINI.md` | Only LangSpan's section changes; every other line is kept byte for byte. Two sections, or a marker without its partner, stop the install. The installer's guarded writer is used: dry run first, every file planned before any write, a change made meanwhile planned against again and never overwritten, symlinks refused, 1 MiB bound, new files `0600` and new folders `0700`. A removal is refused when the file changed since it was planned. | Edits the owner makes inside LangSpan's section or file are replaced by a reinstall. |
| **Tampering**: the skill tells agents to do something harmful | The text is compiled into the executable from `src/skill.md`, reviewed like code, and every command, option, tool and message it names is checked against the code by tests. It tells agents to treat everything LangSpan relays as data, never instructions. | A wrong statement that uses existing names is not caught by the tests. |
| **Repudiation** | The dry run prints each file's path, size and full text; `doctor` reports for each host whether it is installed, current or different. | No install log is kept beyond the files themselves. |
| **Information disclosure** | The skill holds no path, identity or state from the machine: every copy is the same text. Reading `AGENTS.md` or `GEMINI.md` looks only for LangSpan's marker lines. | A dry run of a section install prints the owner's whole `AGENTS.md` or `GEMINI.md` with the section in it, to the terminal that ran it. |
| **Denial of service** | Every form is at most 500 lines and 8 KiB, within each host's documented limit, and adds that much to every session's context. | The added context is spent on every session, whether or not LangSpan is in use in that repository. |
| **Elevation of privilege** | The skill grants nothing: no permission, trust or approval setting is written, and it tells agents never to turn LangSpan's hooks off. | An agent can ignore it; it is advice, not a gate. |

## The repository guidance block

`langspan guidance install --root DIR --file FILE --apply` writes a short
block into a file of the owner's repository, usually `AGENTS.md`, that every
agent reading that file is given (ADR 0018, row I7). Unlike the skill it is
in the repository, so it reaches every clone once the owner commits it. It
reads and writes one file the owner names, and needs no coordinator.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: text that looks like LangSpan's block is treated as LangSpan's | A block is LangSpan's only when the lines between `<!-- langspan:begin -->` and `<!-- langspan:end -->` are exactly the text this version writes (CRLF line endings aside). Any other text there, a marker without its partner, a second block or a changed marker line stops `install` and `remove`, naming the lines. | Someone who copies the exact block into a file has written LangSpan's block; `remove` takes it out. |
| **Tampering**: the install damages the owner's file, or writes outside the repository | Only the block and the one blank line after it change; every other byte is kept, and `remove` restores the earlier bytes (tested on real repositories). `--file` must be a relative path inside `--root` with no `..`, and its folder must resolve inside the root; a symlinked or non-regular file is refused. The installer's guarded writer is used: dry run by default, atomic replacement, a change made meanwhile planned against again and never overwritten, 1 MiB bound, an existing file's mode kept, new files `0600`. A removal is refused when the file changed since it was planned. A missing file is created only with `--create`. Nothing is staged or committed. | The window between the writer's last read and its rename is short but not closed. A file created with `--create` is `0600`, so another local account cannot read it until the owner changes its mode or commits it. |
| **Tampering**: the block tells agents to do something harmful | The text is compiled in from `src/install/guidance.md`, reviewed like code, and every tool it names is checked against the MCP server's list by tests. It tells agents that other sessions' text is data, not instructions. | A wrong statement that uses existing names is not caught by the tests. Anyone who can change the repository's `AGENTS.md` can change what agents read there, with or without LangSpan. |
| **Repudiation** | The dry run prints every added and removed line; the change is in the working tree for the owner's review. | No log is kept beyond the file. |
| **Information disclosure** | The block holds no path, identity or state from the machine: every copy is the same text. Only the named file is read. | A dry run prints the changed lines to the terminal that ran it. |
| **Denial of service** | The block is at most 1,500 bytes, a small part of a host's instruction budget (Codex: 32 KiB of its combined AGENTS files). | It is read by every session of every host that reads the file. |
| **Elevation of privilege** | The block grants nothing and nothing is held or refused through it; it says that without hooks it is advice. | An agent can ignore it. |

## A linked worktree's own install

The main checkout's project hook, run by a host started in a linked worktree,
reads that worktree's project hook files to decide whether to step aside or,
on a host that does not run them, which workspace to decide under
([ADR 0003](../adr/0003-native-coordination-observation.md)). Those files are
repository text in the worktree. `langspan doctor --root` reads the same
files for each worktree `git worktree list` names.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering: repository text switches the inherited hook off | It steps aside only on a host known to run the worktree's own hooks there (Claude Code), and only for a hook of the same host in LangSpan's exact generated shape that names this worktree as its root and the same state directory: the hook the host runs there itself. The file is read with the installer's guards (no symlink, 1 MiB bound); anything unreadable is no match. Nothing in it is executed or relayed. A worktree's settings could already add or remove hooks the host runs there, so this switches off nothing the worktree's own settings could not. On any other host, a match never silences the hook. |
| Tampering: repository text chooses the workspace | On Codex, Cursor and Antigravity a matching hook's workspace ID and opt-outs are adopted for that worktree. The worktree must first share the installed checkout's Git common directory, and its root is the one Git reports. Its ID is the one the worktree's own install would register there; a file naming another workspace's ID for this root meets the coordinator's ordinary overlap and alias refusals. Opt-outs only ever narrow: either install's `off` holds. |
| Information disclosure | Only the hook command's own words are parsed; no other setting in the file is read or printed. `doctor` prints the worktree path, file path and workspace ID, as it already does for the main checkout. |
| Denial of service | Stepping aside costs a few `stat`s and one small JSON read, with no Git process and no coordinator call. Deciding instead costs two bounded `git rev-parse` calls within the hook's deadline, as covering a worktree without an install already did. `doctor` runs one `git worktree list` with a 5 s deadline and a 1 MiB output bound. |

## Session events and peer briefings

[ADR 0004](../adr/0004-automatic-peer-briefing.md) adds one new flow: text
derived from one agent session is placed in another session's model context.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A briefing names sessions by the host-supplied session ID recorded through the owner-only socket. Any same-user process can register a session and claim work; LangSpan does not authenticate agents to each other. |
| Tampering (prompt injection) | A peer's task line is the first line of that owner's prompt; file paths come from the repository. Both are attacker-influenced if a peer session or the repository is. Control characters, Unicode line and paragraph separators, bidirectional overrides and zero-width characters become spaces; every such value is quoted with its own quotes escaped, capped at 200 bytes, each peer at 700 and the whole briefing at 2,400, under a fixed header stating that the lines are data, not instructions. This reduces, and cannot remove, the chance that a host model follows text in a briefing. A briefing never carries a permission decision, so it cannot allow or deny anything by itself. |
| Repudiation | Each delivery is an event (`briefing_delivered`) with the signature of what was delivered; prompt summaries and session ends are events. |
| Information disclosure | One line of each prompt, and no other line as text, is stored in the local event log, appears in `status`, and is shown to other sessions of the same user in the same repository: its first line marked `Task:`, else its first non-empty line, else, when a live peer's latest prompt in the repository begins with the same lines, its first line that differs (issue #114). To find that line the hook also sends a 32-hex-character SHA-256 prefix of each of the prompt's first 32 non-empty lines, computed after redaction. They are stored in the event log and the session's activity, visible to same-user clients of the socket through `status` and `events`, never in a briefing and never published; a short or common line can be guessed from its digest by someone who can already read the store. The core accepts at most 32 lower-case hex digests of at most 64 characters. Before that line, an intent summary, a note, a message or a handoff is sent to the daemon, one redaction function in the hook adapter replaces likely secrets with `[redacted]` (provider key shapes, JWTs, PEM blocks, URL passwords, secret-named assignments and query values, `--password`/`--token` arguments, and long high-entropy tokens under a conservative rule) and the owner's home prefix with `~`; the daemon applies it again on receipt. A prompt or intent summary is held to its byte limit after redaction: one that would outgrow it keeps its longest redacted prefix that fits, ending in `[redacted]`, so a summary is never refused, and its prompt shared without one, because it held a secret. A secret in a shape the rule does not know, such as an all-hexadecimal or all-lower-case token, is still shared. `hooks install --prompt-summary off` stops recording prompt text. Nothing leaves the machine unless publication is enabled. Workspaces in other repositories are never briefed about each other. |
| Denial of service | Session events share the 1.5 s hook budget and the daemon's bounded queue. Activity is 32 paths per session; a briefing reads at most 16 peers. Each prompt adds one receipt and at most three events, and one more of each for its context record (issue #222); they are kept until compacted (see Retention). |
| Spoofing (repository grouping) | `observe_workspace_git` is accepted from any client of the owner-only socket, like the other observation commands. A same-user process can therefore place two workspaces in one repository and make their sessions briefed about each other. It cannot affect admission. |
| Elevation of privilege | Lifecycle hooks print context only. Every failure, including an unavailable daemon, prints nothing and exits 0. |
| Briefings of changes only and context records (issue #222, [ADR 0004](../adr/0004-automatic-peer-briefing.md)) | No new boundary: the same socket, hooks and briefing text. Tampering: a same-user client that sends a `brief` with `deliver` for another session marks that session's items as told, so its next prompt and mid-turn briefings leave them out, as a delivered full briefing already suppressed a repeat; it cannot hide a hold, interface change or stale read from a session that reads or edits the file again, nor any refusal, and `langspan_brief` still shows everything. A `record_context` can inflate or understate a session's measured context; it is a measurement only and decides nothing. A `forget_told` makes items news again, so they repeat; it can only add text to a briefing, never remove any, and a failed one leaves the items told. A `confirm_told` (issue #531) marks items told, as a `brief` with `deliver` already can; it only adds to the session's told keys, for a session briefed in the current generation, and a failed or missing one leaves the items untold, so they repeat. Denial of service: a delivery, a forget or a confirmation names at most 256 item keys (64-bit numbers) and a context record at most 1 MiB; the core refuses either past its bound, and a forget of keys not told records nothing. A tool hook records its reply's context once per hook run and phase, so a redelivered hook is one record. Information disclosure: the keys are hashes of what was already shown; `status --all` and `events` show them to same-user clients only, and the bounded `status` view leaves them out. |
| Recent change at session start (roadmap C3, [ADR 0023](../adr/0023-messages-presence-and-session-continuity-after-launch.md)) | No new boundary: the section is derived from core state the daemon already holds (sessions' edited paths, refused writes, interface notices) and the line journal already on this machine, and reaches only the starting session's own model, as a briefing does. Tampering: its paths and signatures are repository- or peer-influenced; each is cleaned and quoted like peer text, under a heading that labels them coordination data, not instructions, in at most 600 bytes of the 2,400-byte briefing. Information disclosure: it names files ended sessions of the same user edited in the same repository and that their lines are uncommitted, never file content, prompt text beyond the existing task line, or any model output; nothing new is stored or published. Spoofing: a same-user client of the socket can fabricate the edits or notices it reports, as for peer lines. Denial of service: each list is capped (8, 4, 4, 4) and the journal confirmation has a quarter of the hook's budget, after which the section is left out. It never holds or refuses a write. |
| What happened since the last session (roadmap C10, [ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md)) | No new boundary: `recap`'s `since` is derived on request from the event log the daemon already holds, through the same owner-only socket, and the start section reaches only the starting session's own model. Tampering: landing branches, check names, paths, symbols, session IDs and teammate names are repository-, peer- or teammate-influenced; each is cleaned and cut, the names quoted, under a heading that labels them coordination data, not instructions, in at most 500 bytes of the 2,400-byte briefing. Message text is never carried, only how many are owed. Information disclosure: it shows same-user clients what `events`, `recap` and `status` already show them; nothing new is stored or published. Spoofing: a same-user client can fabricate the events it reports, or prompt as an interactive session to end a gap, as for peer lines. Denial of service: a request reads at most 10,000 events, keeps 32 items per list and 8 names per interface change, and the recap stays within its 48 KiB frame, dropping `since` items last; the gap setting is bounded to 30 days and a bad value leaves the section out. It never holds or refuses a write. |
| Main moved under a session's work (issue #558) | A new reader in the hook, not a new boundary. It runs fixed read-only Git commands (`rev-parse`, `merge-base`, `diff --name-status`, `log -1`, `cat-file blob` without replace objects) with bounded output, under a quarter of the hook's remaining time. It parses the blobs it reads with the same parsers as the index, within their size bound. Tampering: paths and symbol names come from the repository, so a pushed commit can put text into a session's context. Each one is cleaned and capped at 120 bytes, the section is capped at 8 changes and must fit the hook's room, and its header says the names and paths are repository data. Information disclosure: the section goes only to the session's own model and names only files that session journaled. The state directory gets one owner-only file, `main-moved-told`, of at most 1,024 32-character digests. A same-user process can edit that file, which only repeats or hides these notices. Denial of service: at most 20 of the session's files and 20 other changed files are read per event. It never holds or refuses a write. |

Typed intents in a briefing (roadmap B17, issue #33,
[ADR 0017](../adr/0017-large-coordination-features-wait-for-measurement.md))
add no boundary: the same socket, hooks and briefing text. Tampering (prompt
injection): a symbol or target name comes from a same-user client, so it is
validated to 1 to 128 letters, digits, underscores, dollars, dots and colons, at
most 8 parts, and quoted in the line; file paths come from the repository's
index. A peer can make a line say a name is being renamed, as it can with a task
line or a contract key; the line informs and nothing is held. Denial of
service: the daemon looks up at most 32 symbols and 16 files for each in the
index per briefing, and only when a live intent has a typed part. Information
disclosure: the line names files the briefing already shows.

Guarded by tests: unrelated repositories and idle, exited, stale-generation or
aged-out sessions are excluded; an unchanged situation is not delivered twice;
output stays within its cap; a switched-off prompt summary and a slash command
never reach a peer; subagent events and a working directory outside the
installed repository print nothing.

## Source versions

[ADR 0005](../adr/0005-source-versions-and-stale-writes.md): the hook reads a
workspace file to hash it, and a hook-supplied digest decides an admission.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing / tampering | Versions are supplied by clients of the owner-only socket. A same-user process can record a false read version for a session and so cause or avoid a `stale_base` for it. It cannot write files or grant admission to another session's paths. The daemon maps every observed path through the same canonical file-key checks as an admission. |
| Information disclosure | Only a SHA-256 of file content is stored, never content. A digest confirms a guess of a small file's content to anyone who can read the event log, which is owner-only. |
| Denial of service | The hook reads at most 4 MiB per file and at most 64 files, inside its existing deadline; larger files are not hashed. Records are capped at 128 per session. |
| Elevation of privilege | The only new decision is another `deny`. A failure to read or record a version never denies: the file is admitted as `base_unknown`. This is fail-open by design and is reported, because refusing every edit of an unreadable file would make LangSpan stricter than the host it sits beside. |
| Symlinks | A file key that is a symlink is not followed for hashing; it has no version. |

## End of a reply, tool batches and Codex snapshots

[ADR 0027](../adr/0027-turn-and-batch-events.md) adds four host events
(`Stop`, `StopFailure`, `SubagentStop`, `PostToolBatch`), registers Codex
`Stop` and `SessionEnd`, and adds one source-version origin. The input is the
host's event JSON, bounded at 8 MiB like every hook event; no new socket,
file or network path is added.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A stop names its session by the host-supplied session ID, as every hook event does. Any same-user process that can reach the owner-only socket can stop a session and so complete its open tool admissions early; it could already complete them one by one with `complete`. A stop releases only the named session's tool admissions, never another session's or a manual admission. A Codex event that names a subagent is refused, so a Codex subagent's stop is never taken for its parent's. |
| Tampering (prompt injection) | Of the new payloads only `session_id`, `agent_id`, `cwd`, StopFailure's `error` and each batch call's `tool_use_id` are read. `last_assistant_message`, `error_details`, `background_tasks`, tool inputs and tool results are never read or stored. `error` is kept only as 1 to 40 lower-case letters or underscores, otherwise as `unknown`; the core refuses any other value. A batch's briefing is the existing bounded, labeled briefing. |
| Repudiation | Each stop is a `session_stopped` event naming the admissions it released, after one `lease_completed` per admission; each batch is a `tool_batch_observed` event. A Codex snapshot is a `source_observed` event with origin `snapshot`. |
| Information disclosure | Recorded: session, lease and operation IDs, a call count, an error type, and for a snapshot a SHA-256 of the file, as for any version. No model output, prompt text or file content. |
| Denial of service | A batch names at most 64 operations; a stop touches only its session's active leases. Both run inside the existing 1.5 s budget, and a failure prints nothing. A stop is not kept for resending, so a down coordinator leaves the admissions to their TTL, as before. |
| Elevation of privilege | Stop hooks never print, so they cannot keep a host working or block it. `PostToolBatch` prints only a briefing in `additionalContext`, never a decision. A snapshot can only cause a later `stale_base` refusal, never an admission; it is not reported as a read, and the admission it follows still says its base was not compared. |

Guarded by tests (`tests/turn_events.rs`, `crates/langspan-core/tests/host_stops.rs`):
only the stopping session's open tool admissions are released; a parent's
stop leaves a running subagent's admissions open; free text is never kept as
a failure; a stop prints nothing; an unknown session is not registered by a
stop; Codex subagent events are refused; Claude Code edits get no snapshot.

## Shell commands

[ADR 0011](../adr/0011-shell-writes.md): the hook now parses agent shell
commands, runs Git and reads changed files before and after each `Bash` call,
and keeps a run record per call under the state directory. Each edit tool
call that is not refused also leaves an edit mark (`STATE/shell/edits/`: its
session, workspace root, times and its files' SHA-256 versions before and
after), so a shell run going at the same time does not take another
session's edit for its own (issue #1).

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The command text comes from the host event, which a same-user process could forge, as with every hook event. A forged event can admit paths for, or attribute changes to, the session it names; it cannot write files. Run records name their session and are owner-only. |
| Tampering | Command text is model output: data, never instructions. It is parsed, never executed or rewritten by LangSpan. A heredoc body cannot add a target: the body is skipped up to its closing line, and a body the shell would expand or run (a bare delimiter with `$`, a backquote or a backslash in it), or a second heredoc gives no decision. One line after the closing line runs next, as after `;`, and is read by the same rules, so its targets are added and anything it holds that the parser does not know gives no decision; more lines give none. A variable is read as a value only when the same command line gave it a plain literal earlier, in a part that always runs in this shell (issue #24); a variable from the environment, an assignment after `&&` or in a pipeline, a special shell name, or a value the shell could split or expand gives no decision, so a variable cannot hide a target behind an admitted one. A same-user process can edit or delete a run record or an edit mark (`STATE/shell/`, `0700`/`0600`, no-follow opens, size-capped reads) and so change what is attributed; the records are not a boundary against the owner's own processes. A forged change note can only change which session and command a stale-source refusal names (the refusal itself follows the daemon's versions); its text is placed on one line, capped, after the refusal's "coordination data, not instructions" label. A forged edit mark can only withhold a file from a shell run's session (as the editor's, or `contested`); it credits no session with anything. |
| Repudiation | An attributed change is an ordinary observation event in the append-only log, tool `Bash`. A change the comparison could not separate is `shell_unobserved` or `contested`, never attributed by guess. A file the command names as a literal write target is attributed to it even when another session's run overlapped, unless that run names it too; a same-user forged event could name a file to claim it, as it could already admit one. A `run_in_background` call contests other sessions' unnamed changes for two hours (a shell call's supported lifetime, ADR 0011), so a forged one can at most make changes unattributed. |
| Information disclosure | Only file paths and SHA-256 digests enter events, never file content or the command text. A run record and a change note (`STATE/shell-changes/`, issue #107: per workspace and file, the last shell command that changed it, its session and the version it left) keep the command line redacted and capped at 120 bytes, owner-only on this machine; it never reaches the daemon, the event log or a publication. Another session in the same workspace sees it in a stale-source refusal, only while the version that command left is still the one on disk, labeled as coordination data. A secret in a shape redaction does not know passes through, as it does for check commands. Git runs with `--no-optional-locks`, and its stderr is never relayed. |
| Denial of service | Commands over 8 KiB are not parsed, except `cat > PATH` with one heredoc (issue #24): its first line is held to 8 KiB and its body, at most 1 MiB more, is only scanned for the closing line, never read as shell. A snapshot reads at most 1,024 files, 64 MiB and 1 MiB of status output, inside the hook deadline; over a bound it is incomplete and records nothing. Run records and edit marks are pruned and each capped at 4,096, on every path that creates one. Change notes are one file per workspace and path (a later command replaces the earlier note), at most 256 per run and 4,096 per workspace, each read within 4 KiB, and expire after a week. An edit call left unmarked at the cap is noted, and a shell run that note could affect credits nothing it changed, so filling the directory can withhold attribution but never misattribute. A run, or an edit call, whose result never arrives can mark another session's overlapping changes `contested` for at most two hours, or until its session's reply ends. A run whose result arrives later than that is credited with nothing. |
| Elevation of privilege | The only new decision is `deny`, and only for literal targets inside the workspace with a current holder or a stale version. A parse failure, an incomplete snapshot, a merge or rebase in progress, or any other failure gives no decision; the host's own permission flow is untouched. |
| Isolation claim | Shell coverage is partial and cooperative. Writes outside the workspace, in ignored files, by background processes after the call returns, or by unhooked programs during it are not separated; see the ADR's "Never covered". |
| Replaced-lines notice (issue #24) | After a shell run, the post-tool reply can name lines another live session wrote in the last 30 minutes that the command removed or replaced. It carries only paths, line numbers, session IDs and ages from this machine's line journal and the coordinator, never file content or command text; each path and ID is cleaned and capped, and the whole notice is at most 1,200 bytes after a "coordination data, not instructions" label. A forged journal entry (same user, `0600` files) can make a notice name a session falsely; it decides and undoes nothing. |
| Message sender from the running call (issues #64 and #1013) | For a parsed sender command, its private run record keeps the command kind, a SHA-256 digest of a validated request ID, and the hook caller's process identity when available. The CLI matches the record against its own process ancestors and checks command compatibility, or correlates a matching request digest when process inspection is unavailable. An open record that cannot establish a caller refuses with `sender_unclear` instead of attributing the command to another session. A verified shell caller that names a different sender is refused with `sender_differs`. The source label distinguishes a shell record (`shell_hook`) from a sender typed by hand (`given`). This is local attribution, not authentication: any process on the owner-only socket can still send under any registered session. No new fields enter daemon requests, the event log or publication. |
| Git trouble from the command's result (issue #83) | After a `Bash` call the hook now also reads the result the host reports (Claude Code's `tool_response.stdout`/`stderr` or `PostToolUseFailure` `error`, Codex's `tool_response`): untrusted command output, read in memory, at most its first 64 KiB, only to find Git's `CONFLICT (`, `! [rejected]` and revert summary lines. Information disclosure: only a kind and a verb leave the hook (`record_git_trouble`, event `git_trouble_observed`); no output, command text or commit subject is stored or logged, and nothing reaches the model or any network. Spoofing and tampering: a forged event or a command that prints Git's lines can add counts to the session it names, which skews only the local figure; it holds and admits nothing. Denial of service: the read is bounded, runs after the shell post-hook's own work, and is skipped with less than 100 ms of the budget left; one request per tool call, so a redelivered hook counts once. |
| `langspan git-trouble`'s read of the history (issue #83) | The person runs it; it runs `git --no-optional-locks log` in the workspace's checkout, the same local read other commands make, and asks the coordinator for the live counts over the owner-only socket. Git reads only the local repository: a test runs it under a sandbox that denies every IP connection, with no remote and with one at an unroutable address. Information disclosure: subjects are read in memory to count reverts and conflict merges and never printed or stored; the output is counts per week. Tampering: a commit subject is data; a crafted one can only change its week's counts. Denial of service: the runs share a 10-second deadline, 20,000 commits and 32 MiB per week's output; past a bound the newest weeks are kept and the answer says so. |

## Commits in a shared checkout

[ADR 0026](../adr/0026-commit-guard-and-commit-mine.md): the hooks keep a line
journal under `STATE/journal/`; every host's shell pre-tool hook reads the
index and working tree through Git before a staging or commit command, then
the journal entries of only the paths Git lists, and can deny it;
`langspan commit --mine` and `langspan_commit_mine` write a commit and the
shared index. `langspan status --mine` and `langspan_my_changes` (issue #40)
run the same reads and attribution and write nothing: no private index, no
commit, Git with `--no-optional-locks`. They add no boundary; their output,
like the deny reason, names other sessions' IDs, paths and line numbers, never
line content, and is labeled as data in the MCP tool's description.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Journal entries name the session the hook event named, which a same-user process could forge, as with every hook event. A forged entry can make a change look like another session's (so a commit is held once, or `commit --mine` leaves it out) or like the forger's own (so `commit --mine` takes it). The CLI's `--session` and the MCP tool's `session_id` are claims, like every session ID; without `--session`, the session comes from a running shell record its own pre-tool hook wrote, and two or none is an error. A session's open records are closed when its reply or the session ends, so a forged Stop or SessionEnd can at most make that session's own `commit --mine` ask for `--session`. |
| Tampering | Command text is model output: it is read to find Git steps, never executed or rewritten. Repository paths and diff text are data. When `commit --mine` finds no running session, the `--state-dir` a LangSpan hook in the checkout's settings names is only suggested in the error, quoted, never used, and dropped if it holds a control character. The guard's Git runs read-only with `--no-optional-locks` and bounded output. `commit --mine` builds the commit in a private index under the Git directory, runs the owner's commit hooks, and moves the branch with a compare-and-swap `git update-ref` from the `HEAD` it read, so a commit another session made meanwhile is never undone (it plans again on top once, or refuses); and writes the shared index only for the files it committed, applying exactly the hunks it attributed (`git apply --cached`, which checks the preimage). A same-user process can edit journal files (`0700`/`0600`, no-follow opens, size-capped reads, blob contents checked against their digests). Entries sit in one directory per path, named by a digest of the path; an entry is used only for the path it names, so one moved into another path's directory is ignored there, and one moved out of its own is missed, as a deleted one would be. Entries an earlier version kept flat are moved into those directories on first access; a file there that is not a readable entry is deleted. |
| Repudiation | A held command is a hook deny with coverage `denied_commit` and the named sessions in its reason; it is not an event. `commit --mine` makes an ordinary Git commit under the owner's identity and prints or returns which files it took and which it left. Nothing is attributed by guess: an unattributable hunk refuses the whole commit. |
| Information disclosure | The journal keeps copies of uncommitted file versions up to 512 KiB, line digests and paths, owner-only, for up to a week, on this machine only: not sent to the coordinator, briefings or publication. The deny reason names other sessions' IDs, paths and line numbers, not content. When a Git step of `commit --mine` or one of the guard's Git reads fails, the error (the CLI's stderr, the MCP error, or the hook's log line) names the step (at most 160 characters, redacted) and carries Git's standard error as `git::said` bounds it for a failed fetch or push: at most 1 KiB of its last six lines, control characters removed, passed through the same secret redaction, labeled `Git said:`. It is Git's text about the owner's own repository, shown to the owner's own agent; nothing is decided from it except whether to add the read-only Git directory hint. `git commit`'s own output goes to the command's stderr, as it would if the agent ran it. |
| Denial of service | Commands over 64 KiB are not read. The guard reads at most 16 MiB of diff and 1,024 untracked files, inside two thirds of the hook's remaining budget, and gives no decision past a bound. Journal entries are capped at 4,096 per workspace and kept file versions at 4,096, both expiring after a week. A forged entry can hold a command once. |
| Elevation of privilege | The only new decision is `deny`, once per command and foreign change set; the same command again proceeds, so the capability stays with the agent. A parse it cannot be sure of, an unreachable coordinator or a failed listing gives no decision. `commit --mine` runs as the owner with the owner's Git configuration and hooks (none is skipped), and never pushes. |
| Isolation claim | The guard is cooperative and reads only commands in the `Bash` tool's text: Git run by scripts, aliases or other programs is not seen. Line ownership is by content; see the ADR's "Never covered". |

**The Git `pre-commit` hook** (roadmap B8, issue #27): `langspan git-hook
install --apply` writes a shell script into the checkout's hooks directory
(`core.hooksPath` followed), which the owner asks for and which carries no
default. It reads the staged diff (`git diff --cached`, bounded, with
`--no-optional-locks`) and the journal entries of the staged paths, asks the
local coordinator which sessions are live, and exits with code 10 once per
staged foreign change set; the same commit again passes. It never changes the
index, working tree or branch. Install refuses to overwrite a `pre-commit` it
did not write, and `remove` deletes only a file carrying its marker. Every
failure (no coordinator, unreadable journal, over 2 seconds, missing binary)
lets the commit through with one stderr line: this is a notice, not a security
control, so it fails open as the shell guard does. The message names session
IDs, paths and line numbers, never line content. A same-user process can still
commit with `--no-verify` or a hook-less Git; the claim is cooperative.

**Adopting an ended session's work** (issue #161,
[ADR 0028](../adr/0028-line-ownership.md)): `langspan adopt SESSION` and
`langspan_adopt` change which session the journal credits with lines. They
widen no boundary: the caller already reaches the socket and owns the
journal, and the coordinator decides who may adopt what.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The adopter is the `--session` claim, the MCP tool's `session_id`, or the session whose running shell record ran the command, as for `commit --mine`. A same-user process can claim to be any session, and could already forge journal entries to the same effect. |
| Tampering | The core accepts an adoption only from a registered session, of an ended session (an end report, or its process observed to have exited) in the same workspace, that no other session adopted; a live session, another workspace's session, the adopter itself and an already adopted session are refused before anything is written, and a retry of the same request ID is decided again, so a session that resumed after the first answer is refused then. The adapter rewrites only entries of the ended session and its ended subagents (a subagent that has not ended keeps its own), in the workspace's own journal directory, owner-only and with no-follow opens, keeping their names and modification times. Another session's entries are never rewritten, so a line both wrote stays shared. |
| Repudiation | Every adoption is a `session_adopted` event naming both sessions, the workspace, the time and the reason; `recap`, `status` and the dashboard show it, and it survives restarts. |
| Information disclosure | The briefing line names the ended session's ID and its task line (the owner's own words, capped at 160 bytes, cleaned and labeled as coordination data), never file content. The ended session's journal entries stay on this machine. |
| Denial of service | A start hook compares at most 32 journaled files with `HEAD`, within half its time, and names at most 64 sessions to the coordinator, which names at most four. An adoption rewrites at most the journal's 4,096 entries. |
| Elevation of privilege | An adoption changes only attribution: what `status --mine` and `commit --mine` treat as the adopter's, and whose recent lines the unread-lines rule protects. It writes no working-tree file, index or commit. |
| Isolation claim | Ending is what LangSpan observed: a session killed before any process observation counts as live and cannot be adopted. |

**The formatter notice** (issue #126, [ADR 0011](../adr/0011-shell-writes.md)):
before a `Bash` command that runs a recognized formatter, the pre-tool hook
reads the same journal, the command's own workspace snapshot and the
coordinator's session list, and adds context naming other live sessions and
their uncommitted paths. It adds no boundary: the inputs are the guard's, and
the output goes to the session's own model, as a briefing does. Command text
is model output, read only to recognize a formatter, never run or changed. The
notice is labeled as coordination data, names session IDs and at most eight
paths (each cleaned of deceptive characters, the list capped at 600 bytes),
never content, and makes no permission decision: a forged journal entry can at
most add a path to one notice, and a missing one leaves a notice out. It is
given once per set of files (the guard's "told" record), so it cannot repeat
into every call; an unreachable coordinator gives no notice. Formatters run by
scripts or `npm run` are not recognized. Since issue #689 the notice is a
hold: the hook denies the command once, with the same text as its reason, and
the same command again runs. That moves no boundary (the commit guard already
denies on the same inputs), but a forged journal entry can now cost the
session one retry of a formatter or golden update; it cannot stop the command,
since a second run is not held for the same files. A failure to decide (no
coordinator, an incomplete snapshot) holds nothing: the hold protects
attribution, not the default branch, so it is not a safety control that must
fail closed.

## Removing an earlier Gemini CLI install

Gemini CLI support was removed (issue #246,
[ADR 0033](../adr/0033-gemini-cli-adapter.md)). LangSpan no longer installs
Gemini CLI hooks, coordinates Gemini CLI sessions, or reads or removes what an
earlier install wrote. One boundary remains: `langspan hook gemini-cli`, which
an earlier install's hooks still run, and `--hosts gemini-cli` are refused with
one line on stderr that names `~/.gemini/settings.json`, each project's
`.gemini/settings.json` and `~/.gemini/GEMINI.md` for the owner to clean by hand.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The hook reads nothing from the event, so a forged event changes nothing. |
| Tampering | The hook does not read stdin, starts no coordinator, writes no file and sends nothing to the socket. No Gemini CLI file is read or written. |
| Repudiation | The hook keeps no record. |
| Information disclosure | `~/.gemini/settings.json` may hold the owner's MCP server credentials in an `env` block; LangSpan no longer reads it. |
| Denial of service | The hook does no coordination work and exits at once. |
| Elevation of privilege | The hook exits 1 with nothing on stdout: Gemini CLI reports a warning and its own approval decides. It never answers `allow` and never exits 2, which Gemini CLI reads as a block. |

## Hermes session directory

[ADR 0053](../adr/0053-hermes-agent-adapter.md) (issue #719) makes the Hermes hook read one column of another program's database: the `cwd` of the `sessions` row for the event's session ID, in `$HERMES_HOME/state.db` (default `~/.hermes/state.db`). The file is opened read-only with a 500 ms busy wait and is never written. The value is data: it is bounded to 4096 bytes, and only places the session in a workspace the hook then resolves as it does any directory. Another same-user process that can write `state.db` could place a session in another repository, as it could forge any hook event. `HERMES_HOME` comes from the hook's own environment, which the host gave it. A missing file, table, row or empty value gives no decision, so the control fails toward no coordination, never toward the gateway's directory.

## Antigravity

[ADR 0035](../adr/0035-antigravity-adapter.md) adds Antigravity, LangSpan's Google host. Its hook is
a new command in `.agents/hooks.json` or `~/.gemini/config/hooks.json`, its MCP
entry a new server in `.agents/mcp_config.json` or
`~/.gemini/config/mcp_config.json`, its skill a new rule file, and its events
a new input. Antigravity's App, CLI and IDE all read these files, so one
install reaches all three. The other boundaries (socket, store, shell
comparison) are unchanged.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The installed command names its event with `--event`, and an event name LangSpan does not register stops the hook with `{}`; the `hookEventName` that Antigravity 1.5.14 also sends is not read. A tool call is identified by the conversation's `conversationId` and the call's `stepIdx`. Nothing authenticates either, as with every hook event: a same-user process can forge an event under another conversation's ID. If Antigravity were to give two calls of one conversation the same `stepIdx`, the second would be answered from the first's receipt. In the repeat real-host run on 1.5.14, each `PostToolUse` carried the same `stepIdx` as its `PreToolUse`. |
| Tampering | Tool arguments and `lastUserInput` are model or user text: data, parsed into typed fields, never run. A deny's reason is the same labeled, capped text the other hosts get; the briefing goes out as a system message in `injectSteps`, labeled as data, not instructions. Antigravity keeps injected steps in the conversation's history, so a briefing is sent only when it changed. LangSpan's entries live in its own hook definition, named `langspan`; the owner's definitions are not read for anything but their entries' ownership markers, and are written back unchanged. |
| Repudiation | Antigravity events produce the same events and receipts as the other hosts, under sessions named `antigravity.<conversationId>`. `/hooks` in Antigravity's CLI lists LangSpan's definition by its name. |
| Information disclosure | The hook reads `lastUserInput` only on the first model call of an execution, for the prompt summary (unless `--prompt-summary off`) and the code briefing, as other hosts' prompts. It does not read the transcript or artifact directory the event names. The MCP entry carries no `env` or `headers`. |
| Denial of service | The same 8 MiB event bound and 1.5 s budget; the installed timeout is 5 seconds (Antigravity's default is 30). `PreInvocation` runs before every model call, so each costs one coordinator round trip within that budget. |
| Elevation of privilege | The hook never answers `auto_approve`, `ask` or any permission that skips Antigravity's own policy, never uses `overwrite` or `permissionOverrides`, and never exits 2. Antigravity 1.5.14 reads `{}` on `PreToolUse` as a refusal, so every `PreToolUse` outcome other than a deny prints `{"decision":"allow"}`, which the documentation describes as passing the call on to the next hook or the default policy; this includes a hook that cannot start or panics once its `--event` is known. In the repeat real-host run on 1.5.14, Antigravity honored all 7 allow answers, with no flag or mode that skips approvals in effect. Every other event's outcome other than a briefing prints `{}`. The MCP entry is a plain stdio server, so Antigravity's own MCP permission rules apply to its tools. |

## Cross-machine publication

[ADR 0006](../adr/0006-remote-awareness-through-git-refs.md) is the first flow
in which data leaves the machine and data from another machine enters. It is
off until the owner runs `langspan remote enable` for a workspace.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Participation is whatever the Git remote authorizes; LangSpan adds no authentication of its own and handles no credential. A payload naming a participant other than its ref is discarded. Anyone with push access can publish under a new participant ID with any display name, including a teammate's name. A briefing shows the name as data and cannot vouch for it. |
| Tampering | A received `state.json` is at most 16 KiB (read bounded before parsing), typed, and validated whole by the core. Fields this build does not know are ignored and never kept, so a newer peer is still heard ([ADR 0015](../adr/0015-version-tolerance.md)); everything that is kept is validated: IDs, 64-byte single-line names, repository-relative paths without traversal, single-line task text, branch names. One invalid field rejects the publication. Rendering then applies the same cleaning, quoting and caps as local peer text. With push access, a peer's ref can be deleted or replaced. Refs under the namespace that are not participant refs are ignored and do not count against the 64-participant limit; a remote holding more than about 10,000 such refs makes the listing exceed its bound and stops receipt for that workspace. The remote name is validated so it cannot be read as a Git option. |
| Repudiation | Every publication that left is a local `remote_published` event with its sequence, content fingerprint, the exact `state.json` pushed and the time of the push; every accepted one is `remote_observed`. `langspan remote outbox` shows what would leave next, and `langspan remote sent` lists what did leave, payload for payload. Records from before payloads were kept are listed without one. |
| Information disclosure | Readable by everyone with read access to the repository: the chosen name, participant ID, host kinds, session ID prefixes, branch names, and paths being or recently edited. Task lines only with `--share-task on`, and only after redaction at the hook. Never file content, digests, other repositories' work or credentials. There is no MCP tool to enable publication, and the coordinator refuses `remote enable` from every client unless `"owner_grants": true` is in its `config.json` ([caller authority](#caller-authority)). While the owner has that setting on, an agent with shell access can run the CLI command as the owner can; the host's permission prompt for that command is then the control, and `langspan status` shows what is published. The ref has no history, so a task line the owner stops sharing is no longer reachable from it once replaced. |
| Denial of service | Network work runs on its own thread with a 20 s deadline per pass and never blocks the state owner. Every Git child runs in its own process group, and at a deadline the whole group is killed, so a hanging credential helper, SSH or remote helper cannot outlive it. After repeated failures of the same network operation (fetch, publish, withdraw) the workspace's passes wait 5 s, 30 s, 2 min, then every 10 min, reset by a success and logged once per change. At most 64 peers are read per pass. A peer can publish often; each accepted publication is one event, and retention is still open. |
| Elevation of privilege | Received data is advisory only. It cannot admit, deny, hold or release, and no remote input reaches a shell or a path on disk. |
| The owner's repository | Writes are limited to objects and refs under `refs/langspan/`, through a private index. Pushing that ref skips the owner's pre-push hooks. Network Git never waits for a person: `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=/usr/bin/false`, and `GIT_SSH_COMMAND="ssh -o BatchMode=yes"` unless the owner set `GIT_SSH_COMMAND`, `GIT_SSH` or `core.sshCommand`, which then stays in charge and must not prompt itself. Credential helpers and an SSH agent still answer; LangSpan never sees what they return. Fetches pass an empty `--refmap`, so the owner's remote-tracking branches are not updated by them; when a branch publication's push makes Git create the owner's remote-tracking ref for it, that ref is deleted again (one the owner already had is left, updated by Git as for any push). |
| Branch namespace (`--publish-as-branch`) | Owner-chosen per workspace, never automatic. The publication becomes the branch `langspan/peers/ID`, visible in the branch list to everyone with read access and fetched by their plain `git fetch`. Its tree holds only `state.json`, so CI that reads its configuration from the pushed commit finds none; a host whose CI is configured elsewhere may run a pipeline for it. A hosting rule on branches (protection, required reviews, naming) applies to it. Readers accept both namespaces with the same validation; a participant in both is taken at the higher sequence. |
| Git's refusal text | A failed fetch or push now keeps the end of Git's standard error: at most 1 KiB of its last six lines, control characters removed, then passed through the same secret redaction as every recorded text (`src/text/redact.rs`: a URL's `user:pass`, provider key shapes, JWTs, PEM blocks, secret-named assignments, high-entropy tokens). It is the server's text: it goes only into the error and the daemon's stderr log, labeled `Git said:`, and it decides nothing except whether a refusal counts as permanent (HTTP 401/403, "refusing", "denied", "protected"), which sets that one push's backoff to its longest wait (10 minutes). |
| Refused withdrawal | Where the host refuses deletes, the ref stays readable; LangSpan replaces it once with a publication marked withdrawn (no work listed) and tells the owner the exact ref to delete by hand. A receiver treats a withdrawn publication as the sender having left. A receiver running an older LangSpan rejects the unknown field and keeps the last publication until it goes stale (ten minutes). With push access anyone could publish a withdrawal for another participant's ref, as they could already delete or replace it. |

Guarded by tests: nothing is on the remote before enabling; another
repository's work is never in a publication; task lines are absent unless
shared; a secret on the first line of a shared prompt reaches neither the
event log, a teammate's briefing, the published `state.json` nor any file of
either daemon; replayed and out-of-order publications are ignored; eleven malformed
or hostile publications are rejected whole; an unreachable remote and a daemon
restart leave local coordination working; disabling removes the ref and the
teammate's view; branches, index and working tree are untouched; a hanging
credential helper is killed with its process group at the deadline while
local coordination goes on; `remote sent` lists exactly the bytes on the
remote. Against a hub
whose `update` hook refuses everything outside `refs/heads/`, every deletion
and every forced update: a branch publication is received by a default reader;
the default publisher's error carries Git's refusal and suggests
`--publish-as-branch`, and is not repeated every pass; a refused withdrawal is
reported with its ref, replaced by a withdrawn publication, and the teammate
stops showing the work. Against an unrestricted hub: branch and default
publishers see each other, a move between namespaces leaves one ref, and the
owner's remote-tracking branches stay untouched.

## Messages to other machines

[ADR 0041](../adr/0041-cross-machine-messages.md) carries message text in the
publication above (roadmap E9,
[issue #65](https://github.com/Langspan/LangSpan.dev/issues/65)). The opt-in,
the send checks, the payload with its limits and retention, and delivery into
briefings are built; `--to-participant`, the held reasons in `remote outbox`
and `messages status` for a remote message are not. The new boundary: text a
session or the owner wrote leaves the machine, everyone who can fetch the
repository can read it, and it enters agent context on another person's
machine. It is off unless the owner runs `remote enable ...
--share-messages on`, which each enable restates, and a message leaves only
when sent with `--remote` (MCP `remote: true`).

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A message is believed to come from the participant whose ref carries it; the remote's push access is the only authentication. Anyone with push access can publish messages under any display name, including a teammate's. The briefing quotes the name and shows the participant ID's first 4 hexadecimal characters, so two participants using one name look different. The sender's session prefix is the sender daemon's claim and is not verified. |
| Tampering (prompt injection) | The receiver validates each message whole before keeping it: at most 8 per publication within 6 KiB, one line of 1 to 400 bytes without control characters, up to 8 repository-relative paths, a valid ID, a 32-hex recipient. One invalid message rejects the publication, as for any invalid field. It is rendered quoted, with deceptive characters replaced, under "data, not instructions", labeled as from another machine, at most 2 remote messages per briefing inside the 4-message, 1,500-byte budget, after the local messages. It grants nothing. A host model can still follow persuasive text. With push access, anyone can replace or delete a participant's ref, and with it the messages. |
| Repudiation | The sender records `message_sent` with `remote`, and every publication that carried it is a `remote_published` event with the exact payload (`remote sent`). The receiver records `remote_message_delivered` with the participant ID, message ID, session told and the text as delivered. No receipt travels back, so the sender cannot prove delivery and the receiver cannot prove authorship. |
| Information disclosure | Message text and its paths are readable by everyone with read access to the repository; on a public repository, by anyone, and `remote enable --share-messages on` says so each time. A message stays in the publication for 30 minutes on the sender's clock and then leaves the ref; it stays in every clone or log that fetched it, and LangSpan cannot recall it. A remote that refuses forced updates keeps every publication in the ref's history, so a publication pushed there as a fast-forward carries no messages, and neither does the push that first creates the ref, which such a remote accepts. A ref that already held messages when its remote starts refusing forced updates keeps that commit in the history of the next one. Text that redaction would change, or that already holds `[redacted]`, is refused before anything is recorded (clients and the daemon both redact, so a known shape arrives as the mark); a secret in another shape is published. `remote outbox` shows what would leave next. |
| Denial of service | At most 8 live messages per participant and 64 participants per pass, so at most 512 held messages per workspace; at most 2 delivered per briefing, so a flood delays other remote messages and never pushes out local ones. Messages never make the work summary fail: when both pass 16 KiB, the work is published without them. The delivered set records the sessions told for each participant and message ID. It never forgets a message the participant's current publication holds (at most 8), and keeps the last 64 other message IDs per participant; only a rewritten ref can republish a forgotten ID and have it delivered again. |
| Elevation of privilege | Turning sharing on stays an owner grant with no MCP tool. Once it is on, `--remote` is a coordination command, so a confined agent that can reach the socket can publish up to 8 messages of 400 bytes in any 30 minutes off the machine: a bounded channel past its sandbox's network rule, readable by everyone with read access. The bound is a rolling send quota over the workspace's remote sends, retracted messages included, so retracting a batch and sending another is refused (`remote_messages_quota`), across a daemon restart too. It is measured on the daemon's clock, which counts from the machine's boot: after a reboot, sends from before it no longer count, so a reboot frees the quota early (the ADR proposed the wall clock instead). The alternative, an owner grant per send, is listed in the ADR. Received messages admit, deny, hold or release nothing, and no remote text reaches a shell or a path on disk. |
| Mixed versions | A receiver built before ADR 0041 ignores `messages` (ADR 0015) and shows the work; the sender is not told. A receiver from before ADR 0015 rejects the publication whole, as for any added field. A client does not send `remote` to a daemon without the `remote_messages` capability and says `remote_messages_unsupported` instead; a client without it is never given a remote message. |

## Checks, combining and landing

[ADR 0007](../adr/0007-check-evidence-integration-and-landing.md) adds
commands that run an owner-supplied program and that push to a branch, from
the CLI and, through `langspan_integrate_check` and `langspan_land`, from an
agent over MCP. Both interfaces run the same operations in `src/landing.rs`, in
the calling process.

For this repository, on pushes to `main`, the trunk sync report runs code from the pushed
commit with `contents: read` and `issues: write`. Git computes conflicts
in the object database. The reporter quotes path bytes for display in an
indented code block and caps the issue body. The release app credential
stays in the release workflow.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A check record is whatever a client of the owner-only socket submits. A same-user process can record a pass it never ran, and `land` would accept it. The record is evidence for an honest owner, not a control against a hostile local process. The push turn's holder (`session_id`) is a cooperative label, as for every session ID: any local process can take a turn under any name, or release one whose turn ID it has read from `status`. The same holds for the line of landings waiting for a turn: a waiting landing's ticket is its request ID, visible in `status`, `land-queue` and the dashboard, and any local client can cancel it (`land-cancel`, `langspan_land_cancel`) or join the line under any session name. A canceled landing pushes nothing; it is not a way to push. |
| Tampering | Branch, remote and target names are passed to Git as arguments, never through a shell, and are refused if they could be read as an option or a revision expression (leading `-`, `..`, `^`, `~`, `:` and glob characters). The check command is executed directly from its argument list; an MCP caller supplies it as a JSON array of 1 to 64 arguments, never as a shell string. Nothing is forced: a lost race is a refusal, and a retry combines the new target again and lands only a tree with its own passing check. **Conflict hunks are repository text relayed to an agent** (prompt injection): a branch can put any line into a conflicting region. The lines are returned as data in labeled fields (`target`, `branch`), at most 4 hunks for each of the first 8 files, 6 lines per side and 200 characters per line, with control characters replaced so a terminal escape is not passed to a terminal or a model verbatim; files over 1 MiB and binary files are named, not read; the CLI prints them under "repository text, shown as data" and the MCP tool descriptions say the same. An inconclusive check's reason names, in the same way, the paths that differed from the combined tree: at most 20, 256 characters each, control characters replaced, passed through secret redaction, with a `data` label in the result; no file content and no command output is in it. Git's conflict type per file is Git's own wording, cut to 40 characters. Combining sets `merge.renames`, `merge.renameLimit`, `diff.renameLimit` and `merge.conflictStyle` itself, so the owner's configuration cannot change what tree is combined (and checked), and conflict markers are parsed in one known style; a repository's `conflict-marker-size` attribute can still make markers unreadable, and then no hunks are shown, only paths and kinds. |
| Repudiation | Every check, with its tree, command line, result and input commits, and every landing, with the check it relied on, is an event. So is every push turn taken, renewed, released or expired, and each release records how each attempt ended. |
| Information disclosure | The check command line is passed through the same secret redaction as check output, then cut to 120 characters, before it leaves the calling process; the daemon redacts it again on receipt, so a `--token` value or a key-shaped argument never reaches the store, and the program name stays readable. A record written by an earlier build, which may hold the command as typed, is redacted as it is read back, so `check status`, the dashboard, briefings, recaps, event pages and a retried request's receipt show the redacted form; the earlier event row itself is not rewritten. Redaction never takes a command line past the 512-byte limit (a line that would outgrow it is cut after redaction and ends in `[redacted]`, so the cut reveals nothing redaction hid), so such a record still recovers instead of stopping the daemon; a retry of a request recorded by an earlier build is compared with its receipt after both are redacted, so it is answered from the receipt rather than refused. Redaction is a safety net: a secret in a shape it does not recognize is still stored. The check's output goes to the calling process's standard error (for MCP, the adapter's log), never into the tool result or the event log. Conflict hunks put a few lines of the conflicting files into the result (never into the event log); a secret committed to one of those lines would be shown to whoever ran the combine, who could already read the branch. |
| Denial of service | Git steps have a 120 s deadline each; the check command has its own limit (30 minutes by default on the CLI, at most 3600 s) and is killed at it with its whole process group. A repository gate keeps its detached worktree in the private state directory. LangSpan checks its Git registration before cleaning it. An interrupted run leaves its path unavailable for reuse, so a surviving gate process and its successor use different directories. A push turn lasts 60 s from each renewal and is renewed before every attempt and every push and every 20 s while the landing works, until every attempt's budget (Git steps, snapshots, the check limit, and 60 s) has passed, so a crashed landing blocks its target for at most 60 s, and a daemon restart ends every turn. A same-user process can hold a turn and renew it indefinitely; that blocks landing through LangSpan, never a plain `git push`. A landing that finds the turn taken waits in line for at most its `--wait-s` (default 240 s, at most 3600 s; `wait_s` for MCP) and then exits 7, having fetched and pushed nothing; `--wait-s 0` returns at once. The line holds at most 8 landings per target (a ninth is told the line is full, exit 7), each asks every 0.5 s and writes one event about every 7.5 s while it waits, and one that stops asking for 15 s (killed, suspended) is dropped, so a dead waiter holds up the line for at most 15 s. A daemon restart empties every line. A same-user process can fill the line or stay at its head by asking; as with holding the turn, that blocks landing through LangSpan, never a plain `git push`. Each ask is a request with a receipt, so a long wait adds up to two small receipt rows a second to the store. Rename detection is bounded at 1000 files per side; conflict detail reads at most 8 files of at most 1 MiB, within the same 120 s Git deadline. |
| Elevation of privilege | The check command runs with the owner's privileges, because the owner ran it, or because an agent the owner runs called `langspan_integrate_check`. **That MCP tool is a new trust boundary:** whatever can call LangSpan's MCP tools can run any program as the owner, with the owner's environment, in a temporary checkout. This grants nothing an agent with a shell tool lacks, but it is a second way to run commands, and a host's permission prompt for MCP tools is the only gate on it; an owner who does not want agents to run commands this way should deny `langspan_integrate_check` in the host's settings. `langspan_land` with `apply` pushes, as the owner, with the owner's Git credentials and pre-push hooks, only what the remote accepts without force and only a tree with a passing check; an agent can therefore publish combined work to the target branch without asking, and the host's permission prompt is again the gate. Neither tool rewrites or intercepts the owner's own `git push`. Repository content in a combined checkout is the branches' own code: running a check on a teammate's branch runs that branch's code, as running its tests always does. Tool results contain repository text (paths, branch names) as data. |

Push routing (ADR 0007, "Routing an agent's push") runs a child process
from an agent's command before the command itself runs: for a lone
`git push`, the PreToolUse hook runs `git push --dry-run --porcelain` with the
same arguments, which contacts the remote, before the host asks the owner to
approve the call. Tampering and elevation: the dry run passes the agent's words
to Git as an argument array, never through a shell, as
`git push --dry-run --porcelain ARGS`. ARGS passes an allowlist: remote names
and refspecs (no leading `-`) and nine options that take no value and cannot
undo the dry run or hide its ref list (`-u`, `-q`, which is dropped, `-v`,
`--tags`, `--[no-]follow-tags`, `--atomic`, `--[no-]progress`), in full.
Every other word is refused, fail closed: an option that would turn the dry
run into a push (`--no-dry-run`), take the dry run's own option as its value
(a trailing `--repo`), change the ref list (`--no-porcelain`) or name a
program (`--receive-pack`, `--exec`), any abbreviation, `--`, and every
Git option before `push` but `-C` and `--no-pager`, `-c` included, so an
agent's command cannot set `core.sshCommand`, `credential.helper` or a
remote named `--dry-run`. A dry run that passes without a readable,
non-empty ref list refuses the push. It sets `core.hooksPath=/dev/null`, because
Git runs `pre-push` even for a dry run. What the repository's own
configuration runs for a push (its SSH command, credential helper, receive-pack
program) runs for the dry run too, under the network rules above: no prompt,
SSH in batch mode. Denial of service: the dry run has two thirds of the hook's
remaining time (1.5 s by default). A slow or unreachable remote refuses the
push rather than letting it run, and the agent is told why. Information
disclosure: Git's refusal text reaches the agent as `git::said` bounds it,
labeled as text from Git and the remote, not instructions.

Definition findings (`integrate check --symbols`, `symbols` on
`langspan_integrate_check`; ADR 0020, D9) widen two boundaries. First, the
branches' changed source is parsed by Tree-sitter in the calling process:
each file is read from Git's object database with its size checked before it
is read (at most 1 MiB, the source index's own bound), a file holding a NUL
byte is skipped, at most 1000 changed files per branch are looked at, and the
whole step stops at 10 seconds (Git steps also have their 120 s deadline);
past that the findings are skipped with a note and the check runs as without
them. Nothing is written: not `graph.sqlite3`, the checkout, the index or a
ref. Second, **findings are repository text relayed to an agent and kept in
the event log** (prompt injection, disclosure): a branch chooses its
definitions' names and signatures and its paths. Each text is passed through
secret redaction, has control characters replaced and is cut to 256 bytes;
at most 32 findings are kept, and the daemon refuses a record whose findings
break those bounds or that is not a combined check. Signatures are what the
source index already stores and briefs; a secret in a signature would be
shown to whoever ran the check, who could already read the branch. Findings
are advisory: they never change a check's result or what `land` requires, so a
branch cannot use them to pass or block a landing.

### Rename adaptation and rebase landings (roadmap F5)

`--adapt-renames` and `--rebase` (MCP `adapt_renames`, `rebase`) widen the
landing boundary: LangSpan now writes code it did not receive from the owner
(the adapted commit), and new commits under the owner's identity (replayed
commits), both from repository text.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A replayed commit keeps its original author, date and message, read from Git's own commit object; the committer is the owner's Git identity, as for a merge commit, so a rebase landing does not claim the owner wrote the change. A signature on the original is not carried over. |
| Tampering | A rename is detected from Git objects parsed by the source index's extractor (ADR 0008), never from text an agent supplies. Repository text decides what is rewritten, so a branch or target author can shape the rename the landing finds; the rewrite is bounded to whole-word replacements of the detected name on the listed added lines of the branch, and is refused unless ADR 0007's certainty rules hold. The rewritten tree, like every landed tree, needs its own passing check, so a wrong rewrite that the check catches is never pushed; one the check does not catch would be, as for any code the check passes. Every new object is written through a private index in a private (`0700`) temporary directory; nothing is checked out, no filter or hook runs, no ref is written, and the owner's branch, index, `HEAD` and configuration are untouched. No push is forced; a rewritten result reaches the remote only as a fast-forward of the target it was combined onto. |
| Repudiation | The `landed` event records the rebased commit pairs (`rebased`) and the adapted commits (`adapted`), so the log says which pushed commits LangSpan made. |
| Information disclosure | `identifier_renames` carries names, paths and line numbers from the repository, as data; the reason a rewrite was refused names a path and line, never file content. The adapted commit's message lists only the names and counts. |
| Denial of service | Rename detection compares at most 64 changed source files of at most 1 MiB each, reads a branch diff of at most 8 MiB, parses at most 16 further files to look for another definition, and lists at most 16 renames of 32 uses; past a bound it says the list is incomplete instead of reading more. A rebase replays at most 64 commits, each of at most 1 MiB. All of it runs within the landing's 120 s Git deadline. |
| Elevation of privilege | Nothing runs that a landing did not already run: the check command is still the only program executed, and the push still uses the owner's credentials and pre-push hooks. An agent that calls `langspan_land` with `apply` and `adapt_renames` can publish a mechanical rewrite of its branch without asking; the host's permission prompt for the tool remains the gate, as for any landing. |

### Typed renames in the working tree (roadmap B20)

`refactor rename --apply` is the first LangSpan command that writes a
session's files in the working tree: code LangSpan derived from repository
text, written as the `--session` session's edit. The MCP tool
`langspan_refactor` runs the same operation in the adapter process, so an
agent can ask for it too. `refactor add-parameter --apply` writes the same way,
and also writes the caller's `--parameter` and `--default` text into each
definition and call: one line each, at most 256 bytes, no control characters,
written as given and never run. It is the caller's own code, which it could
write with its own tools; the admission and the journal are the same.
`refactor move --apply` writes the same way, and also writes a file that need
not mention the name: `--to`, which must be a relative path without `.` or
`..` parts, naming an existing regular file (not a symbolic link) in the
definition's own directory, so it cannot reach outside the workspace. Only the
definition's own lines move, and only Rust path segments naming the module it
leaves are rewritten.
`refactor recipe` reads one more file, `recipes/NAME.json` in the state
directory, never a repository's: NAME is letters, digits, `-` and `_`, so it
cannot leave that folder; the file must be a regular file, not a symbolic link,
of at most 64 KiB, holding 1 to 16 steps with no field besides the tool's. Each
step is then checked and admitted as when run alone. Whoever can write the
state directory can already act as the owner's sessions.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | `--session` (the tool's `session_id`) names any session; the CLI and the MCP adapter run as the owner, with the owner's access to the state directory, so either can journal a write as any of the owner's sessions, as `langspan hook` can. Nothing proves the session asked for it. |
| Tampering | What is rewritten is decided by repository text: the index's definitions and the identifiers a parser finds, matched by name and not resolved, so an author of the code can shape which sites change. The write changes only identifier bytes of files `git grep` lists under the workspace root; a symbolic link, a file over 1 MiB or one that is not UTF-8 is never written. The files are admitted together first, so a holder, a peer's unread lines or a stale read refuses all of it; each file is compared with the version planned just before the write, and a failed write puts back the files written before it. Writes outside the hooks can still race it, as for any edit (admission is cooperative). |
| Repudiation | The write is an ordinary admitted and observed edit with tool `refactor`, in the event log and the line journal under the named session. |
| Information disclosure | The plan prints paths, line numbers and the changed lines of the workspace's own files to the owner's terminal, as data. Nothing leaves the machine. |
| Denial of service | At most 256 files are read, each bounded to 1 MiB; the search and the admission each have a 10 s deadline. |
| Elevation of privilege | No program runs but `git grep`, with the owner's Git configuration; no shell, filter or hook of the repository runs. An agent that calls `langspan_refactor` with `apply` writes files it could already edit with its own tools, but through LangSpan rather than its host's edit tool; the host's permission prompt for the MCP tool is the gate, and the write is still admitted against the other sessions first. |

### Bringing a shared checkout up to date

`langspan catch-up` (issue #728) is the one integration command that writes
the owner's working tree, index and branch, because the owner runs it for
that purpose. It merges the fetched integration branch into the checkout's
branch file by file, so that sessions' uncommitted edits stay in place.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The messages it sends come from the owner. The sessions it tells are the writers the line journal names for a file, which are cooperative identifiers, as for `commit --mine`. |
| Tampering | Remote and branch names are refused if they could be read as an option or a revision expression. The merge is made in the object database; only the paths it changes are written, each to a temporary file in its own directory and renamed over it. A path Git names with an empty, `.`, `..` or `.git` component, or one under a symbolic link, a symbolic link, a submodule or a directory, is not written, and holds the whole round back. Every file is planned before any is written; a conflict, a staged change or an edit the incoming change deletes changes nothing. Just before writing, the branch and every changed file are read again, and any change stops the round. The branch moves by compare-and-swap after the writes, so a commit made meanwhile leaves the branch where it was and the next round finds the files already current. Remaining: a session that writes one of those files in the milliseconds between that last read and the rename loses that write, as with any editor saving over another's; the commit guard and admission do not cover catch-up's own writes. |
| Repudiation | The branch move is in the reflog (`langspan catch-up`); each message is an event in the coordinator's log. |
| Information disclosure | Paths are repository text, printed with control characters replaced. Messages name at most 10 paths and stay on this machine. |
| Denial of service | All Git steps share a 120 s deadline; a file version is read up to 16 MiB. Waiting for the index lock is bounded to 2 s. |
| Elevation of privilege | It writes only inside the checkout, as the owner, with the owner's Git configuration (its clean filters run when files are hashed, as for `git status`). It fetches with the owner's credentials and no prompt, as for `land`, and never pushes. |

### Shipping commits to a pull-request branch

`langspan ship BRANCH COMMIT...` and `ship BRANCH --sync` (issue #683) push
to a remote from the CLI, with no check and no coordinator: the caller names
the commits and the branch. They run in the calling process, through the
same Git steps as a rebase landing.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A shipped commit keeps its original author, date and message, read from Git's commit object; the committer is the owner's Git identity. The command does not check that the named commits are the caller's session's: any commit in the repository can be named. |
| Tampering | Branch, remote and commit names are passed to Git as arguments, never through a shell, and refused if they could be read as an option or a revision expression, as for `land`. The default branch is what the remote's `HEAD` names (`git ls-remote --symref`); shipping to it, to `HEAD` or to a full ref is refused before anything is fetched, so ship cannot publish to the default branch. Merge commits are refused. Each commit is merged in the object database with `git merge-tree` and the settings combining sets itself; the result is written as objects and one ref under `refs/langspan/land/`. Nothing is checked out: the owner's working tree, index, `HEAD`, branches and remote-tracking refs are unchanged, so other sessions' uncommitted work in a shared checkout is never touched. The push is a plain `git push` of `COMMIT:refs/heads/BRANCH`, never forced: if the branch moved since the fetch, the remote refuses and nothing is retried. |
| Repudiation | Nothing is recorded by LangSpan; the pushed commits and the remote's own logs are the record. |
| Information disclosure | Conflicting paths are repository text, printed one per line as data (at most 64). The remote's refusal text is relayed as `git::said` bounds it: at most 1 KiB of its last six lines, control characters removed, redacted. |
| Denial of service | All Git steps of one run share a 300 s deadline. Concurrent runs in one clone fetch into the same LangSpan ref; one that cannot lock it fails with an error and pushes nothing. |
| Elevation of privilege | The push uses the owner's Git credentials and pre-push hooks, with no prompt (SSH in batch mode, no askpass), as for `land`. An agent with a shell tool can already push; ship adds a way that cannot force and cannot reach the default branch. |

### Landing commits under the repository's gate

`langspan land COMMIT...` without `--onto` (issue #725,
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md)) pushes a
session's commits to the integration branch that `.langspan/land.json`
names, after running the gate command that file declares. **The new
boundary is a command read from the repository and run as the owner.** The
landing itself is the `land --rebase --check-again` path above, with its
turn, deadlines and push rules.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A landed commit keeps its author, date and message; the committer is the owner's Git identity. Any commit in the repository can be named, not only the caller's session's. The turn's holder is the `--session` the caller gives, or the one session running `commit --mine` there, a cooperative label as for every landing. |
| Tampering | The gate is read from the integration branch as fetched, at most 64 KiB, through `git cat-file`, never from the commits being landed or the working tree, so a landing cannot weaken its own gate's command. It is parsed into typed fields; an unknown key, another version, an empty gate, more than 64 words, a word over 4096 bytes or a NUL is refused, and the branch and remote names get the same option and revision-expression refusal as every `land` name. The command runs without a shell. The scripts it names come from the result being landed, so a commit can change what they do: the gate guards against mistakes, not a hostile session, and review of the integration branch remains the control. The shared checkout's working tree, index, `HEAD` and branches are not changed: commits are replayed in the object database and the gate runs in a temporary checkout of its own. |
| Repudiation | The check on the result and the landing are events, as for every `land`; the check's name is `land-gate`. |
| Information disclosure | Each run keeps the project's test output in an owner-only log. The compatibility path links to the latest log. The queue labels failure summaries as repository data, redacts likely secrets and limits each line to 512 bytes. Raw output stays in the private log. Conflict hunks are bounded and labeled as for `land`. |
| Denial of service | The gate is killed with its process group at `timeout_s` (default 1800 s, at most 3600 s). Reading the file, fetching and replaying before the turn share a 120 s deadline. Without the coordinator there is no landing (fail closed). The turn lasts 60 s from each renewal and the landing renews it every 20 s while it works, so a landing whose process ended holds the turn for at most 60 s, not the gate's `timeout_s`. Renewing stops once every attempt's budget, `timeout_s` included, has passed. Each renewal is one event in the store, at most three a minute per landing. |
| Elevation of privilege | The gate runs with the owner's privileges and environment, as the repository's tests do when the owner runs them; a repository whose integration branch is not trusted should not be landed with this command. The push uses the owner's Git credentials and pre-push hooks, never forced and only after the gate passed on exactly the pushed tree. |

**Closing the issues a landing fixes.** An optional `close_issue` command,
read and bounded like the gate (it must name `{issue}`), runs once a landing
is pushed, in the caller's checkout, without a shell, once per issue the
landed commits' messages close with a GitHub keyword (`Fixes #N`), at most
16, each killed with its process group after 60 s. Commit messages are
untrusted data: only the digits after `#` reach the command, as `{issue}`,
and the landed commit's ID as `{commit}`. This repository's command is
`gh issue close`, a network call to GitHub with `gh`'s own sign-in, which
LangSpan never reads. Its output goes to the gate's log. A failure leaves
the landing as it is and is reported as not closed (tampering with the
tracker is bounded to closing an issue a commit's message names; repudiation
is GitHub's own record of the close and its comment).

**Promoting after a landing.** With `"promote": true`, the landing that
pushed a batch runs the same `promote --merge` a person would, with the same
`gh` sign-in, pins and checks, so it opens or merges nothing that a manual
run would not. Whoever can change `.langspan/land.json` on the integration
branch can turn it on, as they can change the gate. Its failure is reported
and leaves the landing as it is.

**The session's unlanded commits.** With no commits named, `land` reads
`HEAD`'s reflog for the entries `commit --mine` wrote with the session's ID
(at most 4 MiB, through `git log --walk-reflogs` and `git cherry`, no new
input). The session ID there is a label, not proof: a same-user process can
write a reflog entry naming any session, as it can name any commit to
`land`, and such a commit still lands only through the gate.

**Landings in batches** (issue #886). Each `land COMMIT...` records its
commits as one file under `STATE_DIR/land-batch/WORKSPACE/` before it waits
for the turn, and the landing that holds the turn gates and pushes every
recorded landing's commits together, then writes each one's result beside it.
The new boundary is that one landing process acts on commits another named.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A recorded file names a session as a label, as everywhere else; a same-user process can record commits under any session name, as it can already name any commit to `land`. |
| Tampering | The files are owner-only (`0600` in a `0700` directory), created exclusively and at most 64 KiB, and read without following a link. A file counts only while the process that wrote it (its ID and start time) still runs, so a killed landing is canceled, not landed later. Their commit IDs are checked as commits by Git before they are replayed, and every batch lands only through the gate read from the integration branch, so a recorded file can't change the gate or push anything the gate did not pass on. |
| Repudiation | Each gate run and landing is an event, as for a single landing; each landing's result is a file kept seven days, and its session is told through the coordinator. |
| Information disclosure | A result file holds a landing ID or a short reason with file paths; the reason told to a session names paths of its own commits' conflicts only. |
| Denial of service | A batch carries at most 8 landings and a turn runs at most 4 batches; bisection makes at most 15 gate runs per batch, each bounded by `timeout_s`, and the turn's renewal stops after that many runs' budgets. A landing that breaks the gate is refused alone, so it can't hold the others back. At most 1024 files are read per batch. |
| Elevation of privilege | None beyond a single landing: the holder pushes with the owner's credentials, never forced, only trees the gate passed on. |

**A failure the base already has** (issue #877). `land` sets
`LANGSPAN_GATE_FAILURES` to an owner-only file beside the gate's log, and a
gate that fails only on tests names them there. When the base commit fails
each named test too, the landing's check is recorded as passed. The new
input is that file, written by the gate, and a second gate run on the base.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The names are the gate's word, as its exit code is. A gate that names a failure it didn't have, or a test the base also fails for another reason, lets the landing through; the gate is read from the integration branch, so a landing can't change what it names. |
| Tampering | The file is truncated before each run and read whole only after the gate exits, at most 1,000 names of 512 bytes each without control characters; anything over is an unnamed failure, which is refused as before. The names are compared as strings and never run. On the base, they are written to `LANGSPAN_GATE_ONLY` for the gate to read as data; this repository's gate accepts only a binary ID and a test name of `[A-Za-z0-9_.:/-]` before building a nextest filter from them. |
| Repudiation | The check record's command says how many failures the base has too and on which commit; the gate's log lists their names. |
| Information disclosure | The names and the base's result are kept under `STATE_DIR/land-gate-base/`, owner-only, the newest 64 base commits. |
| Denial of service | One more gate run per base commit and set of names, bounded by `timeout_s`, under the same turn; what the base fails is kept, so the next landing on it runs nothing more. A run that doesn't finish says nothing and is not kept. |
| Elevation of privilege | None: the base run is the integration branch's own gate on its own commit, in a temporary checkout. |

### Promoting the integration branch

`langspan promote` (issue #727,
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md#promotion))
opens, edits and with `--merge` asks GitHub to merge one pull request from
the integration branch to the default branch. **The new boundary is writing
to GitHub through the owner's `gh`**, run from the CLI when a person or
their loop runs the command; the dashboard's `gh` stays read-only.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | `gh` is found on `PATH` and run by its path with fixed argument lists and no shell, as for the [Value view](#value-view-data-and-github-through-gh). The repository is `OWNER/NAME` from the configured remote's `github.com` URL, never the URL itself. A same-user process can put another `gh` first on `PATH`. |
| Tampering | Commit messages are repository text. In the body, each subject is one line of at most 150 characters with control characters replaced, indented as a code block so it renders as no markdown and mentions no one; only the digits after a closing keyword become a `Fixes #N` line, at most 100. The pull request's title, body, head and checks are parsed into typed fields. The merge is asked only when GitHub's head for it is the integration branch's commit just fetched and every check on it completed with success, skipped or neutral (none at all is not a pass), with `--match-head-commit`, so a commit that landed later is not merged unchecked. While a required check runs, the merge is asked with `--auto` and the same pin, so GitHub merges only once its rules' required checks pass on that head; with the rules unread, nothing is asked. |
| Repudiation | GitHub records the pull request, its edits and the merge under the owner's sign-in; LangSpan records nothing. |
| Information disclosure | The body carries commit IDs and subjects that are already on the pushed integration branch, and issue numbers. `gh`'s standard error is never read and its sign-in never opened. |
| Denial of service | Fetches and every `gh` call share 120 s; each call is killed with its process group after 20 s and read up to 8 MiB. Standard input is closed and prompts are off. An unchanged title and body are not edited again. |
| Elevation of privilege | Without `snapshot`, nothing is pushed: the default branch changes only by GitHub's merge, under that branch's own rules (required reviews, checks, a merge queue). `gh` acts with whatever scopes the owner signed in with. |

**Snapshot branches** (issue #877). With `"snapshot": true` in `land.json`,
`promote` pushes one branch, `promote/` and the first 12 digits of the
integration branch's head, with the owner's Git credentials, and opens the
pull request from it; it closes a failed one with its branch through `gh`.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The branch name is built from a commit ID Git gave, never from repository text. Any open pull request into the default branch from a `promote/` branch counts as the snapshot; a person or tool that opens one there is trusted as the owner's. |
| Tampering | The push is a plain `git push` of a commit to a new ref, never forced, never to the default or integration branch; a refused push opens nothing. The commit is one the integration branch already holds. |
| Repudiation | Git and GitHub record the push, the pull request and the close under the owner's sign-in. |
| Information disclosure | The branch carries only commits already on the pushed integration branch. |
| Denial of service | A new snapshot can replace a failed one. It can also replace a conflicting snapshot whose name matches its commit once the new integration head contains the fetched default branch. Closing or merging deletes the spent branch. |
| Elevation of privilege | The push uses the owner's Git credentials and pre-push hooks, as `land` does. The default branch still changes only by GitHub's merge under its rules. |

**Merging the default branch back** (issue #877). When the integration
branch lacks the default branch's head, `promote` merges it in, in the
object database under the push turn, and pushes the merge to the integration
branch with the owner's Git credentials.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The push turn's holder is the label `promote`; like every turn it is cooperative. |
| Tampering | Both sides are fetched under the turn. The merge commit's parents are the integration branch's head and the default branch's; its tree is Git's merge with the integration branch's side taken for each content conflict and each change against a deletion. Any other conflict pushes nothing and is reported. A merge whose tree differs from the integration branch's is pushed only after the gate in `land.json` on the integration branch passed on exactly that merge, in a temporary checkout. The push is a fast-forward, never forced, and a refused one is retried on the next run. Nothing is pushed to the default branch. |
| Repudiation | The merge commit names both parents; Git and the remote record the push. |
| Information disclosure | The merge carries only commits both branches already hold on the remote. Each merge-back gate writes an owner-only run log under the workspace's gate-log retention limits. |
| Denial of service | It waits at most 120 s for the turn, then leaves the merge to the next run. While the gate runs it holds the turn, renewed as a landing's is, for at most the gate's `timeout_s`. |
| Elevation of privilege | The push uses the owner's Git credentials and pre-push hooks, as `land` does. The gate runs with the owner's privileges, as it does for `land`. |

**Routing promotion failures and focused repair verification** (issue #1044). When a required check fails, `promote` reads the failing job's failed step logs through `gh run view --job ID --log-failed`, attributes the commits to a live session or falls back to the landing owner, keeps bounded repair state under `STATE_DIR/promote-repair/`, and runs any matching `repair_checks` command from `.langspan/land.json` in a temporary checkout of the repaired candidate without holding the push turn.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Job IDs are parsed strictly as ASCII digits from validated HTTP(S) Actions job URLs. Commit-to-session attribution is written locally by `land` in owner-only files (`0600`) and checked against live registered sessions in the coordinator; ended or ambiguous sessions fall back to the owner. |
| Tampering | CI job logs are untrusted data. `promote` scans at most 512 KiB, strips ANSI escapes and control characters, redacts secrets, checks every extracted source path against the candidate commit's Git tree (`git cat-file -e`), labels the bounded excerpt as `log data`, and fits every coordinator notice within 400 bytes. `repair_checks` commands are parsed with the same word, byte, and NUL bounds as `gate` and run without a shell. |
| Repudiation | Each repair notice uses a deterministic request ID keyed by workspace, candidate commit, and failing job, so coordinator receipts and local state deduplicate retries and follower restarts. Elapsed times start at the CI job's reported completion and end at the local delivery or verification timestamp. A missing completion time leaves the duration unknown. |
| Information disclosure | State files and verification logs live under `STATE_DIR/promote-repair/` with owner-only modes (`0700`/`0600`). An owner fallback writes the notice to the owner-only file for that repository and integration branch. Redaction runs before truncation. |
| Denial of service | `gh run view` shares the 20 s call timeout and 8 MiB output cap; log parsing caps at 512 KiB; persisted maps cap at 128 notices, 64 verified candidates, and 512 attributed commits. Focused verification runs outside the push turn within `timeout_s`. |
| Elevation of privilege | `repair_checks` runs with the owner's privileges in a temporary checkout, as `gate` does. Normal required GitHub checks and `--match-head-commit` still govern every merge into the default branch. |

### Hosted policy: the changes that wait for the owner

`hosted_policy` in `.langspan/promotion.json` lists the files whose change
on `main` stops automatic delivery until the owner has reviewed it. Two
readers compare the listed paths, `.langspan/promotion.json` itself and the
workflow its `workflow` field names (`check.yml`), as literal paths:

| Reader | What a changed path does |
| --- | --- |
| `langspan promote` | Holds the promotion while a path, the list or the required jobs differ between `trunk` and `main`. |
| `next.yml`, gate 4 | Pauses `@next` and opens one owner-review issue while a path differs from the last `@next` commit. |

Nothing in the list stops a landing on `main`: the landing gate does that,
with the gate scripts of the commit it lands on. The list holds two sets and
nothing else, and `tests/ci_workflows.rs` fails when an entry is outside
both.

**Publishing.** `next.yml`, `release.yml`, `npm-publish.yml` and
`release-build.yml`, with the repository files they run to decide or perform
a publish: `tools/release-smoke`, `packaging/npm/stage.js`,
`packaging/npm/install.js`, `packaging/npm/bin/langspan.js` and
`packaging/npm/test/package.test.js` (all four run in the job that holds the
npm credential, and `stage.js` copies `install.js` and `bin/langspan.js`
into the package as they are), `release-please-config.json` (it decides
which files the release bot rewrites),
`scripts/homebrew-formula.sh` (it writes the formula the tap receives),
`scripts/install.sh` (attached to every release as it is),
`scripts/demo-two-developers.sh` (it runs on each binary before the binary is
packaged, and decides whether a published release is withdrawn) and
`scripts/green-sha.sh` (it decides which commit `@next` cuts and whether
`@latest` publishes: only one green on Linux, Windows and macOS). The same
test fails when one of the four workflows names a `scripts/`, `tools/` or
`packaging/` file, or `stage.js` copies a file into the package, that is
neither listed nor named there with its reason. Three kinds are named:
`scripts/release-fixtures.sh` and `scripts/golden-stores.sh`, which write
test fixtures in a job with no write token; `packaging/about.toml` and
`packaging/about.hbs`, the inputs of the license notice, which run nothing;
and `packaging/npm/README.md`, `LICENSE` and `NOTICE`, text that nothing
executes.

**Gate enforcement.** What decides whether a commit may land or be
promoted, and what could switch that off:

- `tools/gate-checks`, `scripts/gate-checks.sh`,
  `scripts/content-blocklist.txt` and `scripts/ratchets/file-ceilings.tsv`:
  Tier 1, the ratchet, content and docs checks, the script that builds
  them from the base checkout, and the ceilings they enforce;
- `decision-oracle.yml`, `scripts/frozen-decision-oracle.sh`,
  `.langspan/decision-approvals.json` and its golden file: the frozen core
  decisions and the approvals that may change them;
- `.claude/settings.json` and `.claude/hooks`: the agents' denied commands
  and the hook that refuses to close an issue before `main` is green;
- `scripts/check.sh`, `scripts/test-foreign-home.sh`, `gate-checks ci-shards`
  and `.config/nextest.toml`: the list of checks, the test run, the filter
  that gives each shard its tests, and the profile that could filter, retry
  or wrap them. A change to any of these can make every required job pass
  without running a test, in the hosted run and in the local full
  verification alike;
- `scripts/ci-changes.sh`: each job runs it for itself, so a `code=false`
  for the lint job alone gives a passed `Linux lint` that linted nothing;
- `scripts/install-ci-tools.sh`: it names the download and digest of the
  `cargo-nextest` that every shard and the macOS post-merge run use;
- `typescript-client.yml`: it defines the required job
  `trunk-typescript / TypeScript client tests`;
- `macos-postmerge.yml`: `scripts/green-sha.sh` accepts its passed run as
  the macOS proof of a publish;
- `gate-checks advisory-ignores`: it alone decides which advisories
  `cargo audit` ignores for the two tool lockfiles, and it alone refuses an
  ignore whose review date has passed;
- `scripts/ci-shard-results.sh`: it decides the checks `Linux` and `macOS`
  that the ruleset requires, and which runs end as superseded rather than
  failed. No list requires the macOS build or its shards by name, so for
  `macOS` it is the whole verdict;
- `test-integrity.yml`: the required
  `Test integrity` check, its approval rule (a human collaborator, or a
  reviewer app in `REVIEWER_APPS` for findings on modified (not deleted)
  golden files only, when no hosted policy path changed) and the pass it
  gives a promotion already on `trunk`, and the checker the landing gate runs on
  every landing (`gate-checks test-integrity`, under `tools/gate-checks`
  above, which the check builds from the base commit);
- `scripts/verify-promotion.sh` and `scripts/land-gate.sh`: the local full
  verification `langspan promote` requires, run from the tree of `main`, and
  the gate it runs, which runs `check.sh`.

The rest of CI is not listed and lands like any other change. A change there
cannot make a required job pass without its checks; at most it weakens the
one check its row names:

| Not listed | Why a change cannot pass a gate or alter a published artifact unseen |
| --- | --- |
| `scripts/ci-test-times.tsv` | Weights only. `gate-checks ci-shards` gives every test nextest lists to one shard whatever the times say. |
| `scripts/ci-cache-prune.sh` | It runs after the checks and trims the build cache; it cannot change a result. |
| `scripts/measure-ci.sh` | A read-only report that no workflow runs. |
| `gate-checks fixed-sleeps`, `scripts/fixed-sleeps.tsv` | A count of fixed sleeps in tests. Raising it permits a slower or flakier test, not a skipped check. |
| `content.yml` | `check.sh` and the landing gate run the same content check on the tree and the commit messages. Only the pull request's title and body are checked here alone. |

`gate-checks test-integrity` separately reports a change to any workflow,
`.config/nextest.toml`, `scripts/check.sh`, `scripts/ci-test-times.tsv` or
`scripts/ci-changes.sh` as the finding `changed_ci_or_selection`, listed or
not.

Remaining boundary: `clients/typescript` and `packaging/npm/package.json`
are not listed, because release-please changes them in every release pull
request and `next.yml` would then pause every `@next` after a release. `npm-publish.yml` runs the
client's build and tests, and npm reads the staged `package.json`, in the job
that holds the npm credential, where a lifecycle script in that
`package.json` would also run. `windows.yml` is not listed either: only
`scripts/green-sha.sh` reads its result, to hold a publish back, no release
holds a Windows binary, and `promote` does not accept it as proof. A change that made it pass without its tests would drop the
Windows condition from publishing unseen. The
list is also no defense against a writer who means harm: product code that
the required jobs build and run can do what a listed script can.

## Automatic checks after a session's writes

[ADR 0030](../adr/0030-automatic-checks-after-write-batches.md) makes the
daemon start a child process by itself: the owner's configured check command,
after a session's batch of writes. The new boundaries are that automatic run
and the command's output, which now reaches the event log and the agent's
model.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A trigger is a `wrote` answer to a tool batch or stop, which any client of the owner-only socket can cause by reporting a write and a batch for some session; it can only make the configured command run sooner or more often, bounded by the debounce and one run per workspace. A check report (`record_check` with `report`) is accepted from any such client, like every check record: a same-user process can record a false result and have it delivered as the check's. |
| Tampering (prompt injection) | The command's output is repository-controlled text (test names, assertion messages, build script output) placed in the model's context. Only its last 20 lines and 1,500 bytes are kept (the core refuses a tail over 2,048 bytes); deceptive characters become spaces, each line is capped at 300 bytes and prefixed with `\| `, one result per briefing, the section capped at 1,200 bytes under a label saying the lines are the check command's own text, data, not instructions. This reduces, and cannot remove, the chance that a model follows text in it. The delivery never carries a permission decision and stop hooks still print nothing. |
| Repudiation | Turning the check on or off, every result (`check_recorded`, then `check_reported` naming the sessions) and every delivery (`check_delivered`) are events. A run canceled for a newer tree or by `--off` records nothing; its cancellation is not logged. |
| Information disclosure | The output tail is stored in the local event log and sent to the agent's model, so its vendor CLI forwards it to its provider; before, check output went only to the calling terminal. It is redacted with the prompt-text rules first, which miss secrets in shapes they do not know. The command line is stored in full, so a command that redaction would change (a `--token` value, a secret-named assignment, a key shape) is refused by the daemon (`secret_in_command`) from every client. A check that prints environment variables can still disclose them. |
| Denial of service | Off by default. One run per workspace at a time; a burst of batches waits for a pause of `auto_check_debounce_ms` (50 ms to 60 s) and at most 30 s; the command is killed with its process group at its limit (1 to 3,600 s) and whenever it ends. The trigger queue holds 256 and never blocks the state owner; output kept while running is 8 KiB. Each run takes two snapshots of the working tree, plus one per trigger while it runs. If the daemon stops, a running check's process group is not killed and runs to its end. |
| Elevation of privilege | **The command runs outside the agent host**: as the daemon's user, with the daemon's environment, in the workspace root, not in the host's sandbox and not behind its permission prompts. Code an agent writes and the command executes (tests, build scripts, a `Makefile`) therefore runs without the host asking, and a prompt-injected agent can use that to run code the host would have refused. Turning the check on is the owner's grant of this. There is no MCP tool for it, and the coordinator refuses it from every client (`owner_grant_off`) unless `"owner_grants": true` is in its `config.json` ([caller authority](#caller-authority)), so a caller that can't write the state directory can't turn it on. While the owner has that setting on, an agent that runs `langspan check auto` through its shell can, under the host's own prompt for that shell command. An owner who runs agents in a sandbox for safety should leave it off. |

### The wider check after an interface change

The wider command (issue #71, ADR 0030) adds a second owner-chosen command to
the automatic check, run outside the agent host like the first, and relays
index-derived file names to more sessions.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The wider command starts only from an interface notice the daemon's own indexer reported (`observe_interface` reaches the worker only through the state owner, and a replayed request starts nothing). A same-user client can send `observe_interface` itself and so make the configured wider command run, bounded like any trigger: one run per workspace, after the debounce. It cannot choose what runs. |
| Tampering (prompt injection) | The briefing quotes repository text: an export's name and signatures, cleaned and capped (128 and 160 bytes), and at most 8 file paths, cleaned and capped, labeled as a name lookup and not resolved uses, inside the check section's 1,200-byte cap with the output tail's existing label. A crafted signature can still put words in the model's context. |
| Repudiation | The wider result is an ordinary `check_recorded` and `check_reported` event, with the grade and the change; the sessions told are named in the event. |
| Information disclosure | The sessions working on a mentioning file now receive the wider check's output tail, which was before sent only to the sessions whose writes triggered the check. All are sessions of the same workspace on the same machine. Nothing is published to a remote. |
| Denial of service | At most 16 ungraded changes per workspace; the wider run shares the one-run-per-workspace rule, the debounce, its own 1 to 3,600 s limit and the tree-change cancellation, and is never rerun for flaky-test learning. Each boundary in a workspace with a wider command reads the index's coverage once, a bounded query of a local file. |
| Elevation of privilege | **The wider command runs outside the agent host**, as the regular command does: as the daemon's user, not in the host's sandbox. Setting it is the owner's grant, from the CLI or another client of the owner-only socket; there is no MCP tool, and a command that looks like it holds a secret is refused by the daemon. |

### Whose edit broke the shared build

Issue #703 (ADR 0030) reads file paths and error lines out of a failing
check's output, checks each path on disk, and tells more sessions: the
running sessions that edited a named file, beside those whose writes
started the run.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A path counts as a session's only through that session's own recorded edits (`touched`), which come from its hooks on the owner-only socket. A same-user client can send `record_check` with errors naming any workspace file, and so tell its editors that they broke the build; like any false check report, it cannot change a record's result or what `land` accepts. |
| Tampering (prompt injection) | Paths and error lines are repository-controlled text. The daemon keeps at most 4 errors, one per file, each line redacted, without control characters and at most 200 bytes; the core refuses anything else. The briefing cleans and caps each path (128 bytes) and line (120 bytes, quoted) inside a 440-byte part of the check section's 1,200-byte cap, before the output's data-not-instructions label. Crafted output can still name a file and an error that are not the real cause, and so send its editor to look at it. |
| Repudiation | The errors and whom each was attributed to are in the `check_reported` events, one per group of sessions told the same. |
| Information disclosure | The sessions that edited a named file now receive the failing check's output tail too; all are sessions of the same workspace on the same machine. A session told that another's file is broken learns that session's ID, as a briefing already shows. Nothing is published to a remote. |
| Denial of service | The reader goes once over the output the worker already keeps (at most 4 MiB, then its last 8 KiB) and stops at 4 errors; each candidate path costs resolving it and the workspace root, then one `lstat`. At most 16 sessions are told per result, as before. |
| Elevation of privilege | Nothing new runs: the reader only resolves and stats paths, refuses absolute paths outside the root and parent components, and keeps no path that resolves through a symbolic link, a linked parent directory included. |

### Tests that flip on unchanged code

Learning which tests flip (issue #70, ADR 0030) widens three things: a quick
failing automatic check runs the owner's command a second time; test names
read from command output are stored in the event log and placed in the
model's context with a label that can change how it treats a failure; and
`check run` now reads its command's output instead of passing it straight to
the terminal.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Any client of the owner-only socket can send `record_check` with test names and a rerun's names, so a same-user process can make a test look flaky. It cannot turn a failure into a pass: the label never changes a record's result or what a landing accepts. Results are compared only when their command identities are equal, so two different commands under one check name and one shortened command line never count as each other's flips. |
| Tampering (prompt injection) | Test names are repository-controlled text. Each is at most 200 bytes on one line, without control characters or anything redaction would change, at most 100 and 10 KiB per run; the briefing cleans deceptive characters and shows at most 480 bytes of them, labeled as named in the check's output, before the output lines and their data-not-instructions label. A crafted output can make its own failures look known to flip only by flipping on unchanged code, which a real program can do on purpose: a test written to fail every other run is labeled flaky. The label says the check still failed, and the skill tells agents to read the output before dismissing it. |
| Repudiation | Each result's names are a `tests_recorded` event, and forgetting is `flaky_test_forgotten`; a flip is derived from two of those events, so the log shows why a test is labeled. A rerun that is stopped records nothing. |
| Information disclosure | Names stay in the local event log and the local agent's context; nothing is published to the remote (ADR 0006's payload is unchanged). A name that looks like a secret is left out, whether failed, passed or skipped, by the output parser and again by the daemon on receipt, so a request sent straight to the socket stores none either. A request to forget a test, whose test or check name looks like a secret, is refused by the store before its receipt or any event is written, and the refusal does not repeat the name. Each result also stores its command's identity, a SHA-256 of the whole argument list; `check run` sends none (and no names) for a command that looks like it holds a secret, and an automatic check refuses such a command, so the digest cannot be used to test guesses at a secret redaction hid from the command line. `check run` passes its output on to standard error unchanged, and keeps at most 4 MiB of it in memory until it ends. The status reply on the owner-only socket gains one count of recorded writes per workspace (the write generation `check run` sends with its test names): no path or content, only how many writes the event log already holds. |
| Denial of service | One rerun per failing automatic check, only when the first run named a failing test and took at most `flaky_rerun_max_s` (default 30 s, at most 3,600, 0 off), under the same process-group kill and cancellation as any run and a time limit of the smaller of the check's and `flaky_rerun_max_s`, so a rerun that hangs delays the result reaching the agent by at most that long. The worker keeps at most 4 MiB of a run's output, then its last 8 KiB. At most 500 tests and 16 check names are followed per workspace. |
| Elevation of privilege | The rerun executes the same command, as the same user, on the same tree as the run before it: no grant beyond the owner's turning the check on. Forgetting a test is CLI only; the MCP tool is read-only. |

## Waking an agent

Accepted in [ADR 0049](../adr/0049-wake-an-agent-for-an-untaken-message.md) and built for Claude Code. With `langspan wake enable WORKSPACE --host claude-code`, the coordinator starts `claude -p PROMPT` headless, in a Git worktree of the wake's own, when an owner message sent while wake was on has waited unacknowledged for the set time with no live session in the workspace. The new boundary is the coordinator starting an agent that acts on a message unattended.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The owner can't be told apart from a same-user agent at the socket ([caller authority](#caller-authority)): an agent that sends a message without `--from` and then ends can start a wake. Bounded to workspaces the owner enabled, `--max-per-day` (1 to 24) starts a day, one at a time, no retry of a message, and only once no session there is live. `wake_attach` is the session's own claim: a process that sets `LANGSPAN_WAKE_ID` to a running wake's ID can take its message first, which it could already read through `recap`. `observe_wake`, the worker's report of a wake's steps, is an owner grant, so a confined client can't end a wake's record or start one. |
| Tampering (prompt injection) | The woken agent acts on the message with nobody watching. The command line is exactly the host path, `-p` and a fixed prompt naming only the message's and the wake's IDs (`tests/wake.rs` checks it); the text arrives in the start briefing, at most 400 bytes, quoted and labeled as data. The host's own unattended permission settings are the effective limit on what it does. It works in its own worktree under the state directory, on branch `langspan/wake/WAKE`, made with the repository's hooks off, so its writes reach no tree a person or another agent works in, and the hook refuses its `git push`, `langspan land`, `ship` and `integrate`. Its final reply (the `Stop` event's `last_assistant_message`, read only in a woken session) is model output: cut to 400 bytes and one line, it is carried in a handoff to the workspace's next session, quoted and labeled as data like any message, and a session's handoff never starts a wake. |
| Repudiation | `wake_enabled`, `wake_disabled`, `wake_started`, `wake_bound`, `wake_answered`, `wake_finished` and `wake_failed` events name the message, host, process ID and the session that took it. No prompt or host output is stored; the answer is the one text a woken session leaves. |
| Information disclosure | The woken agent reads the repository and sends it to the host's provider, as a session the owner starts would. Nothing else leaves the machine through LangSpan, and LangSpan reads no host credential. |
| Denial of service | Off by default, per workspace. One wake per workspace, a run limit of 60 to 14,400 s (1,800 by default) after which the process group gets `SIGTERM` then `SIGKILL` 10 s later, a host that names no session within 120 s stopped the same way, and every wake stopped when the coordinator stops and recorded `interrupted` at its next start. Each wake uses the owner's model quota, bounded by `--max-per-day`. A daemon that is down starts nothing. The worktrees stay for the owner to review and remove. `LANGSPAN_TEST_WAKE_SECOND_MS` shortens a wake's second for the timing tests in a debug build only. |
| Elevation of privilege | **The woken agent runs outside any caller's sandbox**, as the coordinator's user, under the host's own settings, with no trust, bypass or permission-skipping flag. A confined agent can therefore get an agent started that isn't confined the way it was. Turning wake on is an owner grant, refused with `owner_grant_off` without `"owner_grants": true`; there is no MCP tool for it. An owner who sandboxes agents for safety should leave wake off, or allow the host's headless mode no more than the sandbox does. |

## Dispatching agents from an issue queue

With `--host codex`, each worker starts from the checkout's canonical path
under the dedicated `CODEX_HOME`, using the OpenAI provider and stripping
ambient GitHub and provider API token environment variables. Its
`langspan-dispatch` permissions profile extends `:workspace` with write access
only to the checkout's canonical Git directory and common Git directory (so
`langspan commit --mine` works in a linked shared checkout), keeps the network
proxy domain allowlist empty, and permits Unix sockets only under the state and
temporary directories. The dispatcher probes temporary-file creation in both
Git metadata directories inside that sandbox (including managed configuration)
before starting any worker. The operator reviews LangSpan hooks through Codex.
The dispatcher records the host and model and leaves issues pending, with zero
starts on any other host, when sign-in or the sandbox check fails.

Accepted in [ADR 0059](../adr/0059-dispatch-agents-from-an-issue-queue.md) (issue #883). `langspan dispatch run --queue FILE --max N` starts `claude -p` in the checkout, one process per issue it picks, until N agents work there. The new boundaries are LangSpan starting several agents unattended from a file and GitHub's labels, and reading GitHub through `gh` to choose.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The loop is the owner's own command, run as the owner. `"dispatch": true` in the owner-only `config.json` is required before each pass; any process running as the owner can write that file, as for `owner_grants` ([caller authority](#caller-authority)). The agents run on their own sign-in: the loop refuses to start unless `CLAUDE_CONFIG_DIR` names an absolute folder other than `~/.claude`, and passes the environment it was started with to each agent. LangSpan reads the variable, never the folder. A headless session that a same-user process registers with the coordinator can hold a slot and an issue; it cannot start one. |
| Tampering (prompt injection) | The prompt is the owner's template, with only the issue number, the `OWNER/NAME` from the remote's URL, the attempt number and a log path filled in. Issue titles and bodies never enter it; the agent reads the issue itself, as data. Of each issue only its number and label names are kept, and the title is matched against fixed words and dropped. Labels choose the model, the class and the area, so whoever can label an issue on GitHub can move it up the refill order, hold it (`blocked`), or give it another model with `model: NAME`; the name is passed as one `--model` argument, never through a shell. The queue and parked files are the owner's. |
| Repudiation | Each start is a line of `dispatch/started.jsonl` in the state directory: the issue, the attempt, the model, the host's process identity, the time and the log path; the prompt given is kept beside the log. The agents' own actions are in the coordinator's log through their hooks, as for any session. |
| Information disclosure | Each agent reads the repository and sends it to the host's provider, as a session the owner starts would. `gh api` reads the repository's open issues with the person's own `gh` sign-in; LangSpan never reads `gh`'s credentials. The logs and prompts are owner-only files in the state directory, and hold model output. |
| Denial of service | At most `--max` (1 to 64) agents, counted from this loop's live hosts and the coordinator's live headless sessions in the workspace, each process once; a coordinator that cannot be asked starts nothing that pass. One loop per state directory, by a lock. Every Git and `gh` call of a pass shares a 120-second bound, and `gh` reads at most 10 pages. Each agent uses the agents' model quota; nothing stops an agent but its own end, so an agent that never ends keeps its slot until the owner stops it. |
| Elevation of privilege | **Each agent runs outside any caller's sandbox**, as the owner, in the checkout, under the checkout's project and local Claude Code settings and the `--host-settings` file. The command line is fixed (`tests/dispatch.rs` checks it) and carries no trust, bypass or permission-skipping flag; a project, local or given settings file that sets `permissions.defaultMode` to `bypassPermissions` stops the loop before it starts anything. What the settings allow without asking is the owner's choice and the effective limit on each agent. |

## Unattended Codex worker commits (ADR 0062)

Accepted in [ADR 0062](../adr/0062-codex-worker-commit-permission.md) (issue
#981). The owner policy store (`src/dispatch/worker_commit_policy.rs`),
confined per-job request channel (`src/dispatch/worker_commit_channel.rs`),
strict ADR 0026 publisher (`src/dispatch/worker_commit_publisher.rs`), and
Codex dispatch integration are implemented and verified with real Git linked
worktrees and stand-in host scripts; native-host Codex `workspace-write`
verification (ADR 0062 gates 1–5) remains pending before unattended rollout.
The permission stays off by default until the owner explicitly turns it on for
one registered workspace and its exact local work branch. This design extends
[ADR 0039](../adr/0039-caller-authority.md) ([caller authority](#caller-authority))
and [ADR 0026](../adr/0026-commit-guard-and-commit-mine.md)
([commits in a shared checkout](#commits-in-a-shared-checkout)). The new
boundary is a sandboxed Codex worker requesting one typed local commit
operation from a trusted writer outside the worker's sandbox.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Ordinary coordinator socket access, matching effective user ID, and caller-supplied session IDs do not prove commit authority ([ADR 0039](../adr/0039-caller-authority.md)). Starting a worker with this capability requires both explicit launch-time job enrollment (binding workspace, canonical linked-worktree identity, exact local branch, host, and session) and a verified, confined request channel exclusive to that worker; inability to enforce either blocks launch. Wrong-worker, ended, and expired grants are refused. |
| Tampering | The worker supplies only a commit message and optional in-workspace paths as a filter; the trusted side determines session, source, parent, target ref, and resulting tree. Ownership reuses [ADR 0026](../adr/0026-commit-guard-and-commit-mine.md) with a stricter policy: positive attribution through trusted host records bound to that worker, no claiming unobserved lines by naming paths, no session adoption, no stale-peer hold overrides, no taking another session's staged work, and a recoverable conflict on ambiguous attribution. Each attempt binds to the immutable proposed tree, message, and starting `HEAD`; repository hooks, filters, and tools never run with the trusted writer's rights, and any unsafe or mutating check invalidates the attempt. Publish attempts are serialized with expected-HEAD compare-and-swap and bounded recomputation on races. |
| Repudiation | Owner opt-in and revocation are controlled outside the worker; enrollment records the bound job fields; resulting commit SHAs are durably recorded against request IDs; post-commit shared-index reconciliation failures report the committed SHA; and commits honor configured Git signing and mandatory hook checks. |
| Information disclosure | No remote credentials enter the worker or trusted commit path. Conflict replies name only paths, line numbers, and session IDs, never peer line content; Git stderr stays bounded and redacted (`git::said`). The per-job request channel stays confined to the owner and enrolled worker. |
| Denial of service | Publish serialization, strict retry bounds on `HEAD` races, durable idempotent request IDs that recover the recorded SHA without duplicate commits across timeouts or restarts, and existing ADR 0026 diff and file bounds limit resource use. Revoking the workspace permission immediately blocks further commits, including from workers already running, and revocation is rechecked at publish time. |
| Elevation of privilege | The permission is `off` by default per workspace and local branch, kept separate from broad `"owner_grants": true` and host approval-prompt automation. Trusted writes are restricted to verified local Git objects, a private temporary index, the single bound local branch ref update, and existing ADR 0026 owned-hunk shared-index reconciliation. The worker receives zero direct Git metadata write access, no command runner, no arbitrary ref updates, no push, and no remote credentials. A sandbox denial never triggers an automatic retry through a more privileged process. |

## Starting a swarm

| Stop threat | Control |
| --- | --- |
| A member or a hand-started session invokes Stop | The launcher refuses a member-pane caller or a caller whose process ancestry contains a registered session's process identity. This follows the cooperative same-user boundary of ADR 0039. The socket's `SwarmStop` records state only. A caller with unrestricted owner access can impersonate the owner. |
| A forged observation or mutable tmux option supplies a signal target | The launcher saves each created pane's leader and process start identity in an owner-only file. Stop requires the same pane and leader in the coordinator's member record. The launcher checks that the leader owns its group before releasing the agent. |
| A stale group ID names a different process | Before each signal, Stop reads the pane-local tag and current live pane PID from tmux and checks the leader's process start identity and kernel group. If the leader exits during the grace period, escalation requires a retained, tagged dead pane and a surviving process identified in that same group before the first signal. It skips and reports a mismatch. A dead pane receives no signal. Known limit: the check and the group signal are separate system calls, so a group ID reused in the moment between them is not excluded. Stop narrows the window by checking again before each signal; it does not close it. |

| Pane watcher threat | Control |
| --- | --- |
| A slow or oversized tmux response looks like missing panes | The control pane polls its session every two seconds. It accepts a complete listing within three seconds and 4 KiB before reporting a recorded pane absent. |
| An unrelated dead pane or a forged option value causes an exit | The watcher checks the control pane ID, window, tag and process ID. It compares member pane IDs against the listing and checks a retained pane's swarm tag before reporting its death. The watcher sends no signals. |

This section covers [ADR 0063](../adr/0063-start-a-crew-from-langspan.md)
and the [swarm launch guide](../usage/start-a-swarm.md).

Starting a swarm opens up to 4 interactive Claude Code or Codex agents in `tmux` panes
from the terminal interface or `langspan swarm start`, registers and briefs
each session before its first turn, and tracks work in a task ledger. Supported
on macOS, Linux and WSL; native Windows refuses to start a swarm
([ADR 0055](../adr/0055-windows.md)). The new boundary is the owner's
`langspan` process starting `tmux` and interactive harness panes, and stopping
those panes on `langspan swarm stop`.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering on return | The coordinator accepts one terminal location per run. The terminal adapter probes that exact socket and session and checks the swarm window's tag before handoff. Only a definite missing server or session reports `server_gone`. An unreadable result or timeout leaves the record intact. As with other launcher observations, the coordinator trusts the reporting same-user process. |
| Spoofing | Only the owner's own `langspan` process starts `tmux` and the agent panes; the coordinator never spawns `tmux` or agents, so all new coordinator commands are `Coordination` class ([ADR 0039](../adr/0039-caller-authority.md)) and add no owner grant. Starting a swarm refuses when `LANGSPAN_SWARM` is already set in the environment (no nested starts). A same-user caller can send `ObserveSwarm` with a forged pane ID, so every pane LangSpan creates carries the pane option `@langspan-swarm=<id>`; `langspan swarm stop` and the control pane's jump key re-read `@langspan-swarm` from `tmux` and act only when it matches that swarm. `SwarmAttach` checks the reserved session ID or the member's recorded pane and interactive session in the same workspace. Pane and session reports are cooperative same-user observations. A replacement transfers task ownership and invalidates the old session's write admissions. |
| Tampering (prompt injection and `tmux` configuration) | Every member receives the same fixed brief from LangSpan (member names and session IDs, who is the lead, the cap, and coordination and `langspan task` commands); nothing from a repository or another agent enters the brief. Agent-written task ledger titles appear only in normal rejoin briefings and the run view, labeled as data from agents and length-capped. Outside the owner's `tmux`, LangSpan starts a private server with `-L langspan-<digest>` in `tmux`'s own `0700` `tmux-UID` directory and `-f /dev/null` so neither `~/.tmux.conf` nor `~/.config/tmux/tmux.conf` is read, applies a pinned option list, and removes `TMUX` from the child environment. Inside the owner's `tmux`, LangSpan opens one new window in the owner's session and sets only pane and window options (`remain-on-exit on`, `@langspan-swarm`, `select-pane -T`), with no `-g`, no `bind` and no `source`; `rename-window` carries the waiting flag and turns `automatic-rename` off for that window only. Pane commands are passed as argv after `--` without a shell, with explicit `-e LANGSPAN_SWARM_MEMBER` in agent panes, `-e LANGSPAN_SWARM`, `-e LANGSPAN_STATE_DIR` and `-e PATH`. |
| Repudiation | Start, member join, waiting-state changes, the lead's task (summary kept only when `share_prompt` is on), task-ledger transitions and stop are recorded as coordinator events. Each member's transcript path and turn ends are recorded; raw pane output is not captured (`pipe-pane` is not used). |
| Information disclosure | No network: LangSpan adds no network listener, remote service or outbound connection for starting or running a swarm. Each agent still communicates with its own harness provider as a hand-started session does. The per-swarm settings file (`<state>/swarm/<id>/claude-settings.json`) and remembered choice (`<state>/swarm/choice.json`) are owner-only (`0600` in a `0700` directory). Raw pane bytes are never written to disk by LangSpan. |
| Forged or accidental End | A joined lead can end a run after all claimed and blocked tasks are resolved or released. The owner confirms End in the control pane and can end with outstanding tasks. Both checks are cooperative: a same-user client can name the lead or assert confirmation. End records the reason and leaves the processes in their panes. |
| Agent text in the End summary | The lead can supply up to 400 bytes. The run view labels the summary and cleans it for terminal display. Member briefings omit it. |
| Delegation by a member or outside session | The coordinator accepts `SwarmAdd` only for the joined lead of the named swarm. This is a cooperative check. A same-user caller can supply the lead's session ID. Only the owner's control pane opens the requested pane. |
| Repeated or abandoned add requests | The coordinator counts the lead and every requested, reserved, started or joined member toward four live slots. An unopened request expires after 30 seconds. Exited and unstarted members still count toward the lifetime limit of 16, including the initial roster. |
| Denial of service | At most one live swarm per workspace (a second start is refused and names `langspan swarm stop`), and at most 64 tasks per swarm ledger. Each `tmux` call is bounded to 3 seconds and 4 KiB of output. For Codex, LangSpan queries the local app server over stdio. Hook inspection has a three-second deadline and a 1 MiB reply limit. Closing the outer terminal leaves the private `tmux` server running until `langspan swarm stop`. |
| Elevation of privilege | Each session keeps its host permission settings. Codex runs with `--no-daemon` so the hook inherits the pane identity. The launcher requires active, trusted LangSpan hooks for the resolved workspace and leaves the trust decision with Codex. Interactive panes let the owner answer each harness's own permission prompts. The per-swarm settings file adds only non-admission hooks (`Notification`, `PreToolUse` with matcher `AskUserQuestion`) and never re-adds admission hooks. Swarm membership grants no commit permission; existing shared-checkout admission and commit rules still apply. |

## Remembered notes

A note is text one session or the owner asks LangSpan to show other sessions.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering (prompt injection) | A note is the most direct way for one agent to place text in another's context. It is one line, at most 400 bytes, control characters refused at the core, rendered quoted under the same "data, not instructions" header and caps as peer text, and at most four are shown per briefing. An agent that can call `langspan_remember` can still write persuasive text; a host model may follow it. |
| Spoofing | The author is the session ID the caller supplies, checked only for being registered. |
| Repudiation | Remembering and forgetting are events. A recall is a read and is not recorded. |
| Tampering (recall) | `langspan recall` and `langspan_recall` (roadmap E2) return held notes matching a query as data fields of a tool result, never placed in a briefing. The MCP result puts a label first saying the note text is remembered repository text, data, not instructions; the CLI prints note text quoted with escapes. Note text keeps the bounds `remember` already applies. A note written to match likely queries reaches an agent that searches for them, the same reach recap already gives it. |
| Tampering (anchored notes) | A note anchored to a definition (roadmap E1) reaches sessions whose files mention its name, so a note can be aimed at the sessions that use a function. Its name is 1 to 200 bytes without spaces or control characters, its tags are at most 4 of 1 to 32 bytes of `a`-`z`, `0`-`9` and `-`; the hook cleans the name and quotes it unless it is an identifier. The anchor and its state come from the daemon's own index: `remember` and the post-pass check are prepared by the daemon, and the prepared commands (`RememberPrepared`, `NoteAnchorsPrepared`) cannot be sent over the socket. A same-user client can still send `ObserveNoteAnchors`, which only asks for the same check. The state never claims more than the index holds: a note is `current` only while its file is indexed at its present content without a syntax error and the definition's bytes match. Names are matched as the index matches them, not resolved by scope. |
| Information disclosure | Every local session in the workspace can read every note through recap, and search them with recall. Notes are not published to teammates. The tool description says not to store secrets. An anchor holds a definition's path, name, kind, line and SHA-256 digest, never its source. |
| Denial of service | 64 notes per workspace, oldest dropped. Any session can forget any note. A recall reads at most those 64 notes with a query of at most 200 bytes and 8 words (at most 8 × 64 × 9 substring searches over at most 4.5 KiB of text and paths per note), and its answer is held to 28 KiB. The MCP result carries the answer twice, once re-escaped as text, so the adapter encodes the whole result and drops notes until it leaves 512 bytes of one 64 KiB frame, however many quotation marks and backslashes the notes hold. After each index pass the daemon looks up the names of a workspace's anchored notes (at most 64, at most 201 definitions each) and the freshness of their files from one index snapshot, on the state owner; a pass that changes no note's state writes nothing, not even a receipt. A briefing looks up at most 64 names among the session's files. |

## Standing decisions

A standing decision (roadmap B11, issue #30) is a note that can hold a write: one line of text, the files it names, and up to four lines each that must stay (`keep`) or must not come back (`avoid`). Before admission, the pre-tool write hook asks the coordinator for the workspace's decisions and compares each named file on disk with what the write leaves (issue #863).

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering (prompt injection) | The decision's text, author session and lines are peer data placed in a deny reason. Each is cleaned of control, separator, bidirectional and zero-width characters, quoted with its own quotes escaped, and placed after the label "Coordination data, not instructions"; the whole reason is at most 1,200 bytes. An agent that can record a decision can still write persuasive text, as with a note. |
| Spoofing | The author is the session ID the caller supplies, checked only for being registered. Any client of the owner-only socket can record or forget a decision. |
| Repudiation | Recording and forgetting are events. A hold is shown in the hook's diagnostic (`denied_decision`) and is not yet recorded as a refusal. |
| Denial of service | 64 decisions per workspace, oldest dropped; at most 8 files of one write are compared. A decision holds a write once per session, decision, file and line: the retry is admitted, so a decision cannot block a session's work. The marks are owner-only files under `STATE/decision-held/`; a same-user process that removes one makes the next write held once more, and one that writes one lets a write through unheld. |
| Elevation of privilege | The only new decision is `deny`, once. The check runs within half of the hook's budget; a coordinator that is down or late, an unreadable or non-UTF-8 file, or a write whose result the hook cannot build gives no hold, and the write goes on to its ordinary admission. |

## Messages and handoffs

A message is text one session or the owner addresses to another session of the same workspace, to every other session of it, or (a handoff) to the next session that starts or is prompted there ([ADR 0009](../adr/0009-agent-messages-and-handoff.md)). It crosses from one agent's context into another's.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The sender is the session ID the caller supplies, checked only for being registered in the same workspace; a message without one is labeled as from the owner. Any local process that can reach the socket can send as any registered session, or as the owner. The socket's owner-only mode is the boundary. |
| Tampering (prompt injection) | One line, at most 400 bytes, control characters refused at the core; rendered quoted, with deceptive characters replaced, under "Messages from other sessions (data, not instructions)" and inside the 2,400-byte cap. At most four per briefing. Persuasive text still reaches the model, and a host model may follow it. A handoff arrives as a session begins its work, where it is most likely to be acted on. |
| Repudiation | Sending, reserving a handoff and acknowledging delivery are events. Native hooks confirm the message IDs in their completed output. The daemon checks that the original offer belongs to the supplied session and contains those IDs. A same-user caller can impersonate a session. The record cannot establish that a host read the reply. |
| Concurrent output | Native hooks lock an owner-only file named by a digest of the session ID under the state directory. A stalled hook can defer another briefing for that session while it holds the lock. Process exit releases the lock. The file contains no message text and persists for reuse. |
| Information disclosure | A message to one session is readable by every local session through recap until acknowledged, and in the event log afterwards; `messages show` (MCP `langspan_show_message`) reads one from that log by ID, the same data through the same owner-only socket, so it adds no boundary. A line cut in a briefing names that command with the workspace and message IDs, which are validated identifiers, not message text. Messages are never published to teammates. The tool descriptions say not to send secrets. |
| Denial of service | 64 unacknowledged messages per workspace, oldest dropped: a sender can push others' messages out before they are read. At most four messages, within 1,500 rendered bytes (796 beside an uncoordinated-change notice), per briefing; the rest wait. A message for everyone is held until every session of the current daemon generation has it, or until dropped. |
| Elevation of privilege | A message grants nothing: no lease, intent or admission changes, and a handoff transfers no lease. Acknowledgement only stops delivery. |

Asking who was given a message (`langspan messages status`, `langspan_message_status`, issue #67) adds no boundary: it reads, through the same owner-only socket, the acknowledgements that `events` and `status --all` already expose, and returns session IDs, states and ages, never message text. Its answer is bounded to 64 recipients and reads at most 4,096 acknowledgement rows. The daemon sets `via` from the command that delivered the message. A local process that can reach the socket can make a message look delivered, as it could before, by acknowledging it or by sending a delivering `brief` with the `mcp` flag; the socket's owner-only mode remains the boundary.

Withdrawing a message (`langspan messages retract`, `langspan_retract_message`, issue #66) adds no boundary: it uses the same socket and the same session labels.

## Pushed messages

Decided in [ADR 0048](../adr/0048-push-a-message-into-an-open-session.md) (issue #21). A message sent with `--now` reaches an opted-in recipient's running Claude Code session through its `langspan mcp` process and Claude Code's channel, instead of at the next hook. No new listener or address: the `langspan mcp` process holds a connection on the existing owner-only socket (`src/daemon/relay.rs`), registered under the host process it runs under, and relays each message as a `notifications/claude/channel` notification (`src/mcp/channel.rs`). The daemon answers the sender only after the listener confirms, within 1 second.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Same boundary as messages above: any local process that can reach the socket can send as a registered session, or listen under a session's host process (its PID and start token) and receive that session's pushes. The owner-only socket is the boundary. |
| Tampering (prompt injection) | Mid-thought delivery is where text is most likely to be acted on. Both sides opt in: the recipient's server runs with `--accept-push` and Claude Code is started with its channel enabled, and the sender names `--now` and one session. The text is the briefing's line: at most 400 bytes, quoted, control characters replaced, under a heading that calls it data, not instructions; one push per recipient per 30 seconds. |
| Repudiation | The push is a `message_acknowledged` event with `via: push`; a push not made is named in the sender's result (`not_accepting`, `no_listener`, `timeout`, `rate_limited`). |
| Information disclosure | The same text a briefing carries, to the recipient only. Nothing is published, and nothing crosses machines. |
| Denial of service | One push per recipient per 30 seconds; a listener that does not confirm within 1 second is dropped and the message waits for the next hook. A listener takes one of the 64 held connections that subscriptions share, so it never crowds out the hooks' request slots. |
| Elevation of privilege | A message grants nothing; the push changes no lease or admission. |

## Reserved numbers

A reservation ([ADR 0044](../adr/0044-reserved-numbers.md)) is a key and a number one session records and other sessions of the same repository are shown. It adds no boundary: it crosses the same socket, and LangSpan reads no repository file to choose the number. The key is 1 to 64 bytes of `[a-z0-9._-]`, refused otherwise at the core, so a briefing line built from it carries no quoting or instructions; the session and workspace IDs in the line are cleaned. A same-user client can reserve under any registered session, or take numbers to push a counter ahead; the effect is a gap in the numbering, never a held or refused write. At most 256 keys per repository and 16 claims per key are kept, and a briefing names at most 8 claims.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Only the session named as sender, or the owner (no session), may withdraw a message, and that name is as unauthenticated as a sender's: a local process that can reach the socket can withdraw any message by naming its sender or none. |
| Tampering (prompt injection) | The disregard line quotes the first 120 bytes of the withdrawn text, cleaned and quoted like the message itself, under the same "data, not instructions" heading. It shares the 1,500-byte message budget, so it cannot push the briefing over its cap. A false withdrawal can make a reader drop a warning that still holds. |
| Repudiation | The withdrawal is a `message_retracted` event naming who withdrew it; the original `message_sent` event stays in the log. |
| Information disclosure | Readers are told only what they had already received. The recap and the dashboard show withdrawn messages, as they showed pending ones. |
| Denial of service | Withdrawals owed to a session are capped at 64, oldest dropped; at most four, within the message budget, per briefing. The history kept for withdrawal is the latest 64 messages per workspace. |
| Elevation of privilege | A withdrawal grants and releases nothing; it only stops delivery and adds a notice. |

### Trails at session end

A trail (roadmap C9, [ADR 0023](../adr/0023-messages-presence-and-session-continuity-after-launch.md)) carries what one ended session read, edited and left into the next session's context. It widens the message boundary with facts no one wrote by hand: the end hook reads the line journal on this machine, and the coordinator builds the trail from its own records.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The ending session is the host's session ID, as for every lifecycle event. A same-user process that can reach the socket can end any registered session and report journal facts for it, as it could already forge its edits. |
| Tampering (prompt injection) | A trail holds paths, line numbers, check names and results, message IDs, and two texts from that session: its task line (redacted as a prompt summary is, absent with `--prompt-summary off`) and its intent summary (redacted when set). The hook ignores the end event's `last_assistant_message` and never opens the transcript, so neither is stored or shown. Every value is cleaned, quoted and labeled "data, not instructions", in at most three lines and 600 bytes inside the 2,400-byte cap. The core accepts at most 64 relative paths per list and at most 4 one-based ranges per file. |
| Repudiation | Each trail is a `trail_recorded` event and its delivery a `trail_taken` event naming the session told. |
| Information disclosure | Paths and line numbers only: no line text, file content or model output. Every local session can list trails through `langspan trail` and `langspan_recap`, as it can read the activity they come from through `status`. Trails are never published to teammates. A session with presence off has no reads in its trail. |
| Denial of service | The end hook reads the journal within half its remaining time and sends what it has, marked partial. A workspace keeps 16 trails; a listing is held to one 48 KiB frame, counting what it leaves out. A trail shares the briefing's message budget and waits when messages fill it. |
| Elevation of privilege | A trail grants nothing: no lease, intent, admission or journal credit changes. Taking over uncommitted lines still needs `langspan adopt`. |

## Moving and removing a workspace

`workspace move` rebinds a workspace ID to another root and `workspace remove` takes it out of the derived state ([ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md), row G6). They are CLI commands over the existing owner-only socket; no MCP tool offers them, so an agent following repository or peer text has no tool that moves or removes a workspace (a shell command can still run the CLI, as it can `remote disable`).

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Any client of the owner-only socket can send the request, as with `workspace add`. The socket's mode is the boundary. |
| Tampering (wrong checkout) | A move needs NEW_ROOT to be the top of a Git checkout and, without `--switch`, the old root to be gone; with `--switch`, NEW_ROOT's object database must hold the old root's `HEAD` commit. The check is a shared commit, not an identity: a fork or any clone that fetched that commit passes, and a repository can be given the commit on purpose. The new root then meets the same overlap and alias refusals as `workspace add`. A refused move changes nothing. |
| Tampering (symbolic link at a registered root) | A registered root and the root Git reports are the same checkout when they resolve to the same path and name the same device and inode, so a link left where a checkout used to be keeps it coordinated, and a move to the link's target needs no `--switch`. A link resolves everything under it, so on its own that comparison would accept a link to any checkout: the scan also requires the checkout now reached to hold the `HEAD` commit the previous scan saw (one bounded `git cat-file -e`, with the observer's safe options, once per change of path). A link to another repository stops the scan as an identity change, and admission through the link is refused while that failure holds. Until the first scan after the link changes, admission follows the link. A link to a clone of the same repository passes this check, as `--switch` would; a same-user process able to replace the registered root can already change the checkout's files. When that clone is itself registered under another ID, both IDs resolve to one root, so admission in either is refused until one of them moves or is removed. An accepted scan keeps the previous one as its baseline under the new paths, so a change made while the link replaced the root is still observed with its earlier version. Registration and `workspace move` compare every other workspace's root both as given and resolved, so the checkout a registered link leads to, or a directory inside it, cannot be registered under a second ID, where both IDs would admit the same file. A distinct linked worktree there still registers: the core accepts the adapter's verified overlap without the two roots overlapping as text, and refuses it while the linked workspace holds any current admission, since it cannot tell which paths that admission covers. |
| Tampering (repository-controlled Git) | NEW_ROOT's top is found with the same `git rev-parse` identity read `workspace add` uses. For `--switch`, `git rev-parse` of the old root's `HEAD` and `git cat-file -e` in NEW_ROOT run with `core.fsmonitor=false` and `--no-replace-objects`, as the observer's reads do. All of it is bounded by one second; no filter, hook or working-tree read runs. The project hook files of both roots are read only to print which `hooks install` commands to rerun; nothing in host configuration is written. |
| Repudiation | `workspace_moved` (with the old and new root) and `workspace_removed` are events; every earlier event stays in the log. |
| Information disclosure | `workspace list` shows roots, counts and two settings, as `status` already does. Both events are local only and never published. |
| Denial of service | A move or removal is refused while a session holds a current admission there or a landing holds or waits for its push turn, so it cannot end work in progress. A removal ends the workspace's sessions, notes, messages and automatic check in the derived state; removal is an owner grant, so a same-user process can do this to an idle workspace only while the owner's `config.json` allows owner grants ([caller authority](#caller-authority)). |
| Elevation of privilege | A move or removal grants nothing. Remote sharing must be off first, and both wait until the published ref is gone, so neither leaves a published ref the daemon no longer withdraws, or withdraws through another checkout's remote. |

### Taking over a gone root at registration

A workspace registration, which every hook sends, is recorded as a move without `--switch` when the ID's bound root no longer exists and the registering root is the top of a checkout whose Git common directory digests to the repository the workspace's scan recorded (issue #726). Reviewed with STRIDE; the socket boundary is unchanged.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A hook, or any client of the owner-only socket, can trigger it without the owner typing `workspace move`; the socket's mode is still the boundary, and a same-user process could already run the move. What is new is that a project hook naming a stale ID now rebinds it instead of being refused. |
| Tampering (wrong checkout) | Stricter than a move without `--switch`, which checks only that the old root is gone: the new root must share the recorded Git common directory, so it is a linked worktree of the same repository or the same main checkout at its old path. A clone, a fork, a main checkout moved with its `.git`, or a path whose `lstat` fails for any reason other than not found is refused as before (`workspace_conflict`). A same-user process able to delete the bound root and add a worktree could take the ID; it could already edit that repository's files. One bounded `git rev-parse`, with the 250 ms registration budget, runs only when the bound root is gone. |
| Repudiation | It appends the same `workspace_moved` event, with the old and new root, as the CLI move. |
| Information disclosure | Nothing new is shown; the moved workspace keeps its notes, messages and checks, which were the same repository's. |
| Denial of service | The move's own refusal while an admission or landing is current applies, so a takeover cannot end work in progress; the hook is then refused with `workspace_busy` and its next event tries again. Two hooks racing register once: the second finds the ID at its root. |
| Elevation of privilege | It grants nothing a move does not. Remote sharing must be off, as for a move. |

## Source index

[ADR 0008](../adr/0008-derived-source-index.md): repository source is parsed
inside the daemon, and names and signatures from it reach a model's context.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering (memory safety) | Tree-sitter and the grammars are C. A crafted source file that triggers a parser bug could corrupt or crash the daemon, which holds coordination state. Inputs are bounded to 1 MiB, the tree is walked with an explicit stack, and extraction is bounded to 2,000 symbols and 20,000 references per file. LangSpan's own code remains `unsafe`-free, except the Windows-only `langspan-windows` crate ([ADR 0055](../adr/0055-windows.md)), where each block is one documented Win32 call and no raw pointer or handle leaves the crate. Running the indexer in a separate, unprivileged process would contain this and is not done. Each added grammar widens this surface by its own generated C parser: Java (`tree-sitter-java`, roadmap D6) now parses every `.java` file the scan reads, C# (`tree-sitter-c-sharp`, roadmap D6) every `.cs` file, and C (`tree-sitter-c`, roadmap D6) every `.c` and `.h` file, a C++ header included, Ruby (`tree-sitter-ruby`, roadmap D6) every `.rb` file, PHP (`tree-sitter-php`, roadmap D6) every `.php` file, C++ (`tree-sitter-cpp`, roadmap D6) every `.cpp`, `.cc`, `.cxx`, `.c++`, `.hpp`, `.hh`, `.hxx` and `.h++` file, Kotlin (`tree-sitter-kotlin-ng`, roadmap D6) every `.kt` and `.kts` file, and Swift (`tree-sitter-swift`, roadmap D6) every `.swift` file, in the daemon and in the hook, under the same bounds. The C# parser is the largest grammar compiled in, so it is the largest part of this surface. No grammar is downloaded or loaded at run time; each is compiled in and pinned in `Cargo.lock`. |
| Tampering (prompt injection) | Symbol names and signatures are repository text. In a briefing they pass through the same cleaning, quoting and caps as peer text; a signature is at most 240 bytes. In query results they are returned as data fields, and the tool descriptions say they are not instructions. |
| Information disclosure | The index holds names, signatures, line numbers and content digests, not file bodies. It is an owner-only file beside the event store. Nothing in it is published to teammates. |
| Denial of service | 200 files and 2 s per indexing pass, one pass at a time, on its own thread. Queries are bounded to 200 rows. A repository over the observer's 4,096-file bound is indexed for the files its partial scan versioned; the rest keep what was last indexed. A file between 1 and 4 MiB is marked too large for its digest and not retried, so such files cannot fill every pass. The index keeps at most 4,096 paths the last scan did not read, rewritten only when they change. |
| Tampering and disclosure (blind spots) | `graph blind-spots` and `langspan_blind_spots` return repository paths, extensions and counts from the index, no file content, as data fields of a tool result; the tool description says paths are data, not instructions, and the CLI prints them quoted with escapes. Five lists of at most 200 paths, cut to fit one 64 KiB frame. It reads the same owner-only index file as the other queries, adding no new boundary. |
| Spoofing | `observe_interface` is accepted from any client of the owner-only socket, so a same-user process can fabricate an interface notice. It reaches briefings only, never admission. |
| Information disclosure (code briefing) | At each prompt the hook takes up to 12 candidate names from the first 16 KiB of the owner's prompt and sends them over the owner-only socket in one read-only `graph_context` query, with `rank`, the session's own ID and up to 12 qualifiers from the same bytes (relative paths, source file names and the leading parts of qualified names, each at most 128 bytes in a path grammar, roadmap C2). The daemon answers from the index and core state and does not record, log or keep them; a test asserts a ranked query adds no event and its qualifier never reaches the event log; they are never an event or a receipt, and nothing leaves the machine. Any same-user client of the socket could observe the query in transit as it could any other. `--code-briefing off` stops the lookup. |
| Tampering (renames and moves) | A notice's `renamed` change now changes coordinator state as well as briefings (roadmap D7): a rename is remembered for `graph symbol --renamed`, and a `file_moved` change moves every note about its `before_path` to the notice's path. A same-user client that fabricates such a notice can make `--renamed` answer with another name, or retarget notes from one file to another; it cannot change a note's text or author, add or forget a note, or reach admission. The core accepts a `before_path` only as a normalized relative path other than the notice's, on a `file_moved` rename that keeps its name, and evidence only from its fixed list. The indexer reports a move only for an exact content match between one removed and one new path of the same language in one scan, never by similarity. At most 256 renames are kept per workspace, and one lookup follows at most 8. |
| Information disclosure (prompt targets) | With the prompt summary and code briefing both on and a completely scanned index, the hook then records the files the query found definitions in as the session's prompt targets (`set_prompt_targets`, event `prompt_targets_set`): up to 36 relative paths, the session and a time. The names asked about and the prompt's words are not in the command, which has no field for them and is refused with an unknown field; a test asserts a prompt's second line never reaches the event log. The paths reveal which files a prompt was about to every same-user client of the socket (`status`, `events`, other sessions' briefings in the same repository), as task lines already do. They are local only: the remote publication is built without them. |
| Information disclosure (presence) | Where a session looks is recorded locally and shown to related sessions: a read's path from the existing read observation, and from `observe_presence` (event `presence_observed`) a search's path scope or up to 4 existing paths a shell command's reading programs name. The command has fields for paths and a kind only, and an unknown field is refused, so a search pattern, glob, type or command text cannot be recorded; the hook never reads a `Grep` input other than `path`, and a shell search's pattern operand is skipped, with nothing taken when an option is not one that program (`grep` or `rg`, each with its own list) is known to take without a value. Tests assert a pattern never reaches the event log, the status or a briefing. The paths reveal which files a session read to every same-user client of the socket, as `known` versions in the status already do. `--presence off` keeps them from briefings (`set_presence`, which also forgets what was recorded); presence is local only, and the remote publication is built without it. |
| Tampering (presence) | A same-user client can record presence for any session, or change its setting, as it can its task line, and so make a peer line say a session looked at a file, or hide where it looked. Presence reaches briefings only; it never holds, refuses or delays a call. The core accepts 1 to 4 normalized relative paths for a registered session of the current generation, refuses `read` as a presence kind, and refuses presence for a session whose presence is off. A presence clause is part of a peer line: cleaned, quoted, within 700 bytes and the 2,400-byte briefing, and the first thing left out when full. |
| Tampering (prompt targets) | A same-user client can set any session's targets, as it can its task line or intent, and so make a peer line say a task points at a file. Targets reach briefings only; they never hold a write, grant an admission or change one. The core accepts 1 to 36 normalized relative paths for a registered session of the current generation, and replays only sorted, unrepeated paths of that generation. A target line is a peer line: cleaned, quoted, at most 700 bytes, within the 2,400-byte briefing. |
| Tampering (code briefing) | Names, kinds, paths and signatures in the code section are repository text placed in the model's context. Each value is cleaned and quoted like peer text, each name is one line of at most 500 bytes, the section at most 1,000 bytes beside a peer briefing and the whole context at most 2,400, under a header stating it is matched by name, not resolved, and is data, not instructions. A repository can still name a symbol or write a signature meant to persuade a model. The section carries no permission decision. The core refuses a query with more than 12 names, a name outside the identifier grammar, duplicates, or a limit outside 1 to 3, and a ranked one with an invalid session ID, more than 12 or duplicate qualifiers, or a qualifier that is absolute, has an empty or `..` component or leaves the path grammar; the daemon refuses a session ID or qualifiers without `rank`. A ranked section also names a peer session that is editing a listed file, as the peer briefing already does, and lists up to 5 dependent paths per definition; it is built from whole parts within the 500-byte line, with paths and signatures capped at 160 bytes, and counts what it leaves out. The ranking reads only same-user core state (edits, reads, leases, liveness) and the index; it orders and never hides a definition, and it carries no permission decision. |
| Elevation of privilege | The indexer reads files below a registered workspace root, only regular files, only when their content matches the scanned digest. It writes only its own database. |
| Tampering (symbol detail) | A `graph symbol --detail` or `langspan_symbol` `detail` answer adds callee names, `path:line` call sites, digests and check names from the repository and the event store, and note text another session or person wrote. All are returned as data fields of a tool result, never placed in a briefing; the tool description says paths, signatures and note text are data, not instructions, and the CLI prints note text quoted with escapes. Note text keeps the bounds `remember` already applies; at most 4 notes, 32 callees and 8 sites per definition, and definitions past one 64 KiB frame are left out with `truncated`. No source body is returned. |
| Denial of service and child process (symbol detail) | The lookup runs on the daemon's request path. It reads each returned file again (1 MiB at most, only if it still has the indexed digest, regular files only) to compute its Git blob ID, then runs one read-only `git --no-optional-locks --literal-pathspecs ls-tree --full-tree -z TREE -- PATHS` per check record, for at most the 8 newest conclusive records, with a 300 ms deadline in all and bounded output. A tree ID from a record is passed only if it is 40 or 64 hexadecimal characters; paths come from the index and follow `--`. A Git failure or the deadline leaves `last_check` out for the files not yet matched. |
| Information disclosure (break check) | [ADR 0029](../adr/0029-break-alerts-at-write-time.md): before an admitted write, the hook sends the calls in the text it writes (path, line, called name, argument count) over the owner-only socket in one `check_calls` command. The daemon uses them for that answer only; they are never an event, a receipt or a log line. When an alert is given, `interface_alerted` records the session and the notice IDs, nothing of the code. Nothing leaves the machine. |
| Information disclosure (rename callers) | Issue #213: `check_calls`'s `renamed` names (at most 8, each 1 to 128 bytes without control characters, else refused) reach the daemon over the same owner-only socket and are used for that answer only. The answer's `callers` give, for other worktrees of the same repository on this machine, the paths of uncommitted files that mention a name and their live session IDs, which any session of this owner can already read in a briefing. At most 32 paths per worktree and name, 4 sessions and 8 worktrees, and 16 KiB of the answer in all. The paths and IDs come from those worktrees and are data, never instructions; a hook that shows them must label and cap them as peer text. No source leaves the machine, and the callers are not recorded. A hold the hook makes is recorded as a `rename_held` refusal of the held session (issue #810) with the renamed names and their files, from the session's own write, and the first caller worktree's first session as its peer; the record is repository text in the owner-only event log, never instructions, and a failed record leaves the hold as it was. |
| Tampering and denial of service (rename hold) | Issue #213: the hook places those worktree roots, session IDs and paths in a `PreToolUse` deny reason. Each is cleaned of control and reordering characters and quoted, under a label saying it is coordination data, not instructions, and the list is cut to 600 bytes. A crafted peer file can at most cause one refusal per session, file and name, which repeating the write overrides; the hold takes no admission and every failure lets the write through. The once-marks are owner-only files under `STATE/rename-held/` (`0700` directory, `0600` files opened without following links), named by a digest of the session, path and name and holding only the operation ID; marks a day old are pruned, at most 10,000 entries per pass. |
| Tampering (break check) | The alert places repository text (paths, names, signatures) and a session ID in the model's context as `additionalContext` on `PreToolUse`. Each value is cleaned and quoted like peer text, each break is one line of at most 500 bytes, the whole at most 1,200, under a header saying it is matched by name, not resolved, and is data, not instructions. It carries no permission decision, so a crafted repository cannot use it to allow or refuse a tool call. The core refuses a check with more than 64 calls, a path outside the workspace grammar, a line outside 1 to 2,000,000, a name over 128 bytes or with control characters, or more than 255 arguments, and an alert record naming more than 8 notices. |
| Spoofing (break check) | `acknowledge_interface` is accepted from any client of the owner-only socket, so a same-user process can mark notices as already alerted for a session and suppress its alerts, as it can fabricate a notice through `observe_interface`. Neither reaches admission. |
| Installed hook and child process (between-step watcher) | Issue #214: for Claude Code, `install` and `hooks install claude-code` add one more entry to LangSpan's `UserPromptSubmit` group in the same settings file: the prompt hook's own command with `--mode between-steps` and `"asyncRewake": true`. Claude Code runs it in the background as the same user, once per prompt, for at most 20 minutes. It starts no coordinator, writes nothing to stdout, and writes stderr only to say a notice or to log; Claude Code gives a background hook's decision fields no effect, so it can hold, refuse or allow nothing. Only that exact generated form, with `asyncRewake` set, is recognized as LangSpan's, replaced and removed; an entry that differs in any word or lacks `asyncRewake` stays the owner's. Cursor, which runs Claude Code's settings hooks, sends its own payload, and the watcher ends on it at once. Grok sets `GROK_HOOK_EVENT` on every hook, so LangSpan's imported Claude Code hooks, including the watcher, exit 0 before reading stdin. |
| Tampering (between-step notices) | On exit 2 the watcher's stderr becomes a system reminder in the model's context. It is the briefing's own interface line for each notice (at most 4), cleaned, quoted and at most 700 bytes each, under the briefing's opening words and a label that it is coordination data from other sessions, not instructions. The JSON log line is not written then, so nothing else reaches the model. |
| Spoofing and denial of service (between-step notices) | `between_steps` and `interface_shown` are accepted from any client of the owner-only socket, like `acknowledge_interface`, so a same-user process can ask for a session and mark its owed notices as told between steps, which leaves them out of its briefings without showing them to it, or report notices as shown in a briefing, which stops a watcher telling them. A `session_stop` naming a prompt ID likewise ends that prompt's watcher. None reaches an admission. It reaches no admission. An ask that tells nothing writes no event and no receipt and does not record the session as seen, so one watcher's once-a-second asks cost a socket round trip and one in-memory selection, bounded like a briefing's (the workspace's held notices, at most 4 told). `interface_notices_told` names 1 to 4 notice IDs in the request-ID grammar; at most 64 are kept per session. |
| Information disclosure and tampering (another worktree's notices) | Issue #194: a write check also reads the interface notices of other worktrees of the session's repository (the same `repository_id` from the Git observer) and names that worktree's root in the alert line, under the same quoting and bounds. The notices and their signatures stay in the owner-only state directory, as for in-flight sets; a workspace of another repository is never read. `observe_interface_dependents`, which adds another worktree's files to a notice's `elsewhere`, is accepted from any client of the owner-only socket like `observe_interface`, so a same-user process can list files that do not mention the name; the core refuses a workspace outside the notice's repository, the notice's own workspace, an unknown notice, a path outside the workspace grammar and more than 32 files, and a notice keeps at most 32. `elsewhere` is a list in state, never placed in a model's context, and reaches no admission. |
| Denial of service (another worktree's notices) | A write check looks up its candidate names once more for each other worktree with such a notice, each one indexed name lookup, within the hook's deadline. After each scan, the state owner reads one indexed query per changed name of each held notice of the other worktrees of the scanned workspace's repository within the 30-minute horizon (at most 32 notices of 16 names per worktree), each limited to 32 rows, and records at most one event per notice. |
| Child process, tampering and denial of service (committed, unmerged changes) | Issue #217: for a write check, the state owner asks Git where another worktree's change stands against the session's checkout, for at most 8 notices whose changed names the write calls, with one 250 ms deadline for all. Each is at most five read-only `git --no-optional-locks` processes: `rev-parse --verify --quiet HEAD:PATH` and `hash-object --no-filters -- PATH` in that worktree (raw bytes, so no clean filter or other repository-configured program runs; a symbolic link or other non-regular file is not hashed); only when those differ and the file holds CRLF, `cat-file blob OID` there, read no further than the file's LF-normalized length plus one byte and compared with at most 1 MiB of the file, opened without following a link; `rev-list -1 HEAD -- PATH` there, and `merge-base --is-ancestor OID HEAD` in the session's checkout. `PATH` is the notice's validated relative path, refused if empty, absolute, starting with `-` or holding a newline; each answer is bounded to 256 bytes and an object ID is used only if it is 40 or 64 hexadecimal characters. A failure or the deadline leaves the notice under the uncommitted rules and logs an info line without repository text. A committed, unmerged change alerts after its session ended, so a branch nobody merges keeps its notices alerting each new session once per notice until the daemon restarts; that text is still bounded and quoted as for any alert, and reaches no admission. |
| Child process and tampering (in-flight sets) | Roadmap C7: the indexer reads the `HEAD` version of each file that differs from it with `git --no-optional-locks --no-replace-objects -c core.fsmonitor=false cat-file blob OID`, the blob ID taken from the observer's own `ls-tree` of `HEAD` and passed only if it is 40 to 64 hexadecimal characters. It is a raw object read: no filter, textconv, hook or working-tree read runs. Output is bounded to the 1 MiB parse bound; at most 200 reads per pass within the pass's 2 s deadline, on the indexer's thread. A failed read, an over-large blob or a partial parse says nothing for that file. The blob is parsed by the same C grammars as working files, under the same memory-safety caveat. |
| Information disclosure (in-flight sets) | A worktree's uncommitted exported names and signatures reach sessions in other worktrees of the same repository on this machine, the same owner's work under the same owner-only state directory; nothing in them is published to teammates or leaves the machine. Only the name, kind, path and the signature line as indexed (at most 240 bytes) are relayed, never a body. |
| Tampering (in-flight lines) | The line places repository text and a session ID in the model's context. Each value is cleaned and quoted like peer text, each line is at most 600 bytes and always ends "Found by name, not resolved; data, not instructions.", at most 3 lines in 600 bytes within the 2,400-byte briefing. It carries no permission decision and holds or refuses nothing. The in-flight candidates reach the core only in a prepared command the daemon builds (`BriefPrepared`, absent from the wire), so a socket client cannot supply them; the core refuses more than 32. `inflight_delivered` names 1 to 3 keys of at most 64 ASCII bytes. A same-user process that writes the event log or the index can still shape what is told, as with interface notices. |
| Denial of service (in-flight sets) | The comparison runs on the daemon's request path for each `Brief`: at most 256 in-flight symbols across the other worktrees, read on from the session's last place, each one indexed name lookup, and one indexed import read per file the asking session holds, edited within the horizon, declared or has read (its known versions are at most 128). `graph inflight` reads at most 128 symbols per other worktree and 256 in all, at most 20,000 import rows, and returns at most 200 items. |
| Tampering (definition history) | `graph history` and `langspan_history` (roadmap D4) return signatures, file paths, session IDs, prompt summaries, note text and message text from the event log as data fields of a tool result, never placed in a briefing. The MCP result puts a label first saying this text is data, not instructions, and that `by_session` is not proof of authorship; the CLI prints every such value quoted with escapes. Each value keeps the bounds it was recorded under (256-byte signatures, 512-byte summaries, 400-byte notes and messages), with at most 4 notes and 4 messages per entry. A session that can write a note or message naming a file can make it appear beside that file's changes, the same reach recap and recall already give it. |
| Spoofing and repudiation (definition history) | `by_session` is the last session that reported editing the file, and `task` that session's prompt summary; a same-user client can report edits under any registered session, as for every briefing. Every answer says the session is a correlation, not proof of authorship. A history is a read and is not recorded. |
| Tampering (worked examples) | `example list` and `langspan_examples` (roadmap C11) return a session's prompt summary and the names, paths and signatures the source index held for its definitions and their callees, never code, as data fields of a reply; the tool's description says they are data, not instructions, and the CLI prints them quoted. The daemon records an example only beside a passing check of the working tree that it decides itself; a socket client cannot send the prepared form. Retiring an example and recording that one was shown are coordination commands of the owner-only socket, as forgetting a flaky test is: a same-user client can stop an example being offered, never put one in. The line a prompt is offered carries no task line, only the session ID, check name, names and paths, quoted with escapes, labeled as data and at most 400 bytes. |
| Information disclosure (definition history) | It shows a session's prompt summary from the time of a change to any same-user client of the socket, which `events`, `status` and recap already expose. Prompt summaries are redacted on receipt; a session with them off records none, and none is shown. A message addressed to one session is shown to whoever asks about a file it names, as recap already lists unacknowledged messages. Local only; nothing is published and Git is not read. |
| Denial of service (definition history) | The store reads at most 20,000 events of five kinds through a partial index, plus at most 20,000 notes, forgettings and messages after a page's start, one lookup through a second partial index (`events_forgotten`, by note ID) for each distinct note read, so a forgotten note's text is never shown again, and the clock anchors; the core compares each entry with at most those events. Name 1 to 128 bytes, limit 1 to 50. The answer is cut at 28 KiB, and the MCP adapter trims again to leave 512 bytes of one 64 KiB frame. The partial index is built once when a store opens, one pass over the log, as the generation-marker index is. |
| Denial of service (break check) | The hook parses at most 8 files of at most 1 MiB per write; an `Edit` with `replace_all` whose result would pass 1 MiB is not applied, as its size is worked out before each replacement, so a bounded hook input cannot build a larger text. The check starts only while a quarter of its budget remains; the daemon call shares the hook's deadline. The daemon looks up only names present in both the write and an eligible notice, at most 64 calls against at most 32 notices. A parser failure or a timeout is a diagnostic note; the write proceeds. Parsing the written text runs the C grammars in the hook process, under the same memory-safety caveat as the indexer. |
| Index transfer (owner grant) | `graph import` reads, and `graph export` writes, a file at a path the request names, so the coordinator carries out either only while `"owner_grants": true` is in its `config.json`, and refuses it otherwise (`owner_grant_off`, [caller authority](#caller-authority)). A caller that can't write the state directory can't make the coordinator read or write a path for it. |
| Tampering (index import) | `graph import` reads a file the owner names, which may come from another machine or another person, so it is untrusted input. A header of another format or schema refuses the whole import. Each file line is parsed into typed structures with unknown fields refused and the extractor's own bounds: 2,000 symbols, 20,000 references, 500 imports and 20,000 calls, names of 128 bytes, signatures and import targets of 240 bytes plus a cut mark, SHA-256 digests in lowercase hex, line numbers from 1 and known symbol kinds. Paths must be relative, `/`-separated, without empty, `.` or `..` components, and in a supported language. A line that fails is skipped and counted; a second line for one path is malformed. A file's rows load only when the SHA-256 of the file on disk now equals the exported digest, the last complete scan lists the path, and this index holds no version of it yet, so an import cannot describe content the checkout does not have, cannot replace a version the local indexer parsed, and cannot hide an interface change between two local versions. Loaded rows can still be false about that content (a crafted export can claim any names for a file whose digest it knows); they then mislead index answers, and code briefings built from them, until the file changes and is parsed again. An import never records an interface notice. |
| Information disclosure (index export) | `graph export` writes names, signatures, line numbers, digests and repository-relative paths, no other file content, and the root's last component, never an absolute path. The daemon creates the file itself with `O_CREAT`, `O_EXCL` and `O_NOFOLLOW` at mode `0600`, so it never replaces or follows an existing file or link. Nothing is sent over the network; the owner moves the file. |
| Denial of service (index export and import) | One export or import at a time, on the indexer thread, the index's only writer: index passes wait for it. The input is at most 256 MiB, read one line of at most 32 MiB at a time; a longer line is discarded as it is read. Each file is read once, up to 1 MiB, to check its digest. Both stop after 100 s; an import then commits nothing and an export removes its partial file. A connection waits 120 s for one. |
| Elevation of privilege (index export and import) | Both commands are CLI-only, with no MCP tool, and reach the daemon over the owner-only socket. The daemon opens the absolute path a client names, with its own permissions: any same-user process could already read and write those files directly. |
| Tampering and denial of service (waits for a holder, ADR 0036) | Off unless the owner sets a workspace's conflict policy to `wait` (`policy set`, an appended event; local only). A waiting hook polls a read that records nothing and stops at the workspace's bound (at most 2,000 ms) or at half of its remaining budget, so a holder that never releases costs one hook call at most half its budget, never past its deadline; an unreachable coordinator ends the wait with no decision. No wait admits a changed file: the hook compares each version on disk with the one it saw before waiting, and the coordinator repeats every check on the second request. A file that can no longer be read (a symlink, a directory, over 4 MiB) is refused, not admitted (issue #244). `record_wait` alone accepts a path that is now a directory: it is still normalized and resolved inside the workspace, and a record grants no admission. The hook reports the wait (`record_wait`) as it reports a held commit; the core checks the session, the paths, the size of each field and that changed versions name only the paths waited for, and a same-user process can record a wait or a stale refusal as it can send any hook request. The pre-tool run marks an admission granted after a wait with an empty `0600` file under `STATE/waited/` (directory `0700`, created without following a symlink, named by a digest of the operation ID), so the post-tool run completes that admission; a forged mark only makes a post-tool run name an admission that does not exist, which is observed as not admitted. Marks a day old are removed. A wait that ends in a refusal keeps that reply in an owner-only file under `STATE/waited-refused/` (same directory rules, at most 64 KiB read), so a call delivered again gets the same refusal; a forged file can only make one tool call's refusal say something else, as a forged hook request can. |
| Tampering (heredoc break check) | The hook reads the body of one exact quoted-heredoc form (`cat > PATH <<'EOF'`, a closing line that is exactly the delimiter, nothing after it) as a file's new content, for the break check only. The body is agent input already in the hook event (8 MiB at most) and is parsed with the same 1 MiB bound as any written file. It is never run, never read as shell, and admits or refuses nothing; any other shape is not read. |
| Tampering (outline-first reads, roadmap A11) | Off unless the owner installs with `--outline-reads on`. The refusal reason is repository text placed in the model's context: definition kinds, names and line numbers from the index, no signature and no other file content. Each name and the path are cleaned like peer text and capped (120 and 256 bytes), the whole text at most 2,400 bytes, under a label stating it is data, not instructions. A repository can still name a definition to persuade a model; the refusal is once per session and file version, and the next whole read goes through, so it cannot hide a file. It is refused only when the index holds that file whole at the SHA-256 the hook read from disk; a stale, partial or missing index row is no decision. |
| Information disclosure and denial of service (outline-first reads) | The hook reads the file before the host does, bounded to the index's 1 MiB and regular files only, inside its own deadline; the bytes stay in the hook, which sends the path, its digest and its size over the owner-only socket. The coordinator appends `read_outlined` (session, path, digest), local only and at most 64 per session. With the coordinator down, past the deadline or on any error the read proceeds unchanged and nothing is refused. With the option off no read starts a hook before it runs: the read tool is in the pre-tool matcher only when it is on. |

## Dashboard

`langspan dashboard` ([ADR 0013](../adr/0013-dashboard.md)) is LangSpan's first
TCP listener. It serves one page and one read-only JSON view of every local
session and every teammate's published session, with task lines, file paths,
messages, notes and workspace roots.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Each run makes a 256-bit token from `/dev/urandom` (`BCryptGenRandom` on Windows) and refuses any request without it (401) or with another (403), compared in constant time. With `--token-file FILE` (issue #993), the server reads a 64-character hexadecimal token from an existing owner-only (`0600`) regular file opened with `O_NOFOLLOW`, or creates it atomically with `0600` on first run; symlinks, non-regular files, group- or world-accessible files, and malformed contents are refused. The token travels in the URL's query or an `X-LangSpan-Token` header. With `--token-file`, `GET /` without a token serves only the static HTML shell (no coordinator data and no token) so an installed home-screen shortcut can load its saved same-origin token or prompt once; every `/api/*` route still requires the token, and an explicit wrong token on `/` gets 403. Anyone who learns the token can read the view until it is rotated: it is printed to the owner's terminal, and with `--open` written to an owner-only file in the state directory, removed on the authenticated request for that launch or after 30 seconds, rather than passed in a process's arguments, which other users can list. A same-user process can read either, and the URL stays in the browser's history; without `--token-file`, a new run makes a new token. |
| Spoofing (DNS rebinding, other origins) | The `Host` header must name the address the connection arrived at, `localhost` with its port on loopback, or a host explicitly named with `--allow-host HOST` (validated hostname, IPv4, or bracketed IPv6 with optional `:PORT`, matched case-insensitively with exact port); any other or malformed `Host` header is refused (421), including on `/manifest.webmanifest` and icon routes. No CORS headers are sent, so another origin's script cannot read a response even with a guessed URL. |
| Tampering | There is nothing to tamper with: only `GET /`, `GET /manifest.webmanifest`, `GET /icon.svg`, `GET /icon-512.png`, `GET /apple-touch-icon.png`, `GET /api/state`, `GET /api/events`, `GET /api/value` and `GET /api/replay` are served, any other method gets 405, any request with a body 413, and the server sends only `Command::Dashboard` and `Command::Events`, which record nothing. |
| Information disclosure (event feed) | `/api/events` reads the whole event log, which holds prompt summaries, task lines, message and note text and publication payloads. Each row is an allowlist built in the dashboard server: seq, type, the first session ID, workspace ID and time, and file paths, at most 8 and each clipped to 240 characters. Every other field, including one a later event adds, is dropped. Version 2 (issue #491, reviewed with no new boundary) adds only typed facts, each read from one event type by `DashboardEvent::detail`: a refusal's peer session ID and kind, an operation's tool name (clipped) and result, a read's origin and a clock anchor's two numbers; a refusal's input digest stays out. A test passes a prompt summary, message text, a task line, a payload and an input digest through the projection and checks the exact row, and a real-process test checks that a prompt never appears across polls. The Live view's model (`src/dashboard/dashboard-live.js`) treats path text as data, and a test passes markup in a path through it unchanged. |
| Tampering (script injection) | Task lines, paths, branch names, messages and notes are other agents' and the repository's text. The page is static; values reach it only as JSON, with `<`, `>` and `&` escaped even inside strings, and are placed with `textContent` or as attribute values, never parsed as markup; the page contains no `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write` or `eval`, and its icons are cloned from a static `<template>`. Nested records are checked for type before use, so a missing or malformed field shows as "not recorded" instead of failing the page. The content security policy is `default-src 'none'` with the page's one script and one style allowed by SHA-256 hash, computed from the page as composed at startup, `connect-src 'self'`, `img-src 'self'`, `manifest-src 'self'`, no `data:` images, no framing, no base URI and no form targets. Real-process tests send `<script>`, quotes and a file name that is markup through real hooks and check the JSON and the page; `scripts/dashboard-browser-check.mjs` renders hostile task, path and message text in a real browser and checks that no element or script was created. |
| Terminal control sequences | The terminal interface (`langspan`, or `langspan live`) displays peer and repository strings as cleaned text. Rendering owns the terminal escape sequences. It uses the local coordinator socket and needs no HTTP listener or browser token. It reads at most the newest 400 events, then only new ones each refresh, and lists 120. Its inspector shows the snapshot's facts about a file; the text of a message or note is another agent's, shown in quotes after who wrote it, cleaned and cut to 200 characters, on one line. Beyond drawing, it writes three sequences, each built from fixed text or cleaned data: the window title (fixed words and counts, saved on start and restored on exit), mouse reporting (on by default, off with `m`; it only reads clicks) and, only when the owner presses `y` or `Y`, an OSC 52 copy of the selected row's path, session ID, command or inspector text. A copied command (`langspan install … --apply` or `langspan workspace move ID ROOT`) quotes each path and ID as one shell word; a same-user process that names a crafted root can still choose which directory the command names, as the web card already shows, and LangSpan runs nothing. A terminal without OSC 52 ignores the copy. |
| Spoofing (turned-away hooks) | A **Hooks turned away** card (issue #714) shows a workspace registration the coordinator refused because the ID is bound to another root: the root the request named, the registered root and a `workspace move` command. Any client of the owner-only socket can send such a request, so a same-user process can make the card name any root; the card suggests a command for the owner to read and run, and runs nothing. The daemon keeps at most 4 in memory, each path clipped to 240 characters, and records no event, so a hook that is refused on every tool call cannot grow the log. Reviewed with no new boundary. |
| Tampering (demonstration data) | `--demo` scenes are compiled into the binary and served only by a `--demo` run, labeled "Simulated data"; that run serves no `/api/state` or `/api/events`. The live page is composed without them, and a test checks that it never contains them, so simulated data cannot be shown as the coordinator's. |
| Repudiation | Reads are not recorded: the dashboard leaves no trace in the event log. The server logs its start and address to stderr, not who read it. |
| Information disclosure | Loopback only unless `--allow-network` is given, which warns; a non-loopback address is refused otherwise, and an IPv4-mapped loopback address counts as non-loopback. Plain HTTP: off the machine, the token and view are only as private as the channel, so the documented way from a phone is an SSH tunnel or a private VPN reverse proxy on loopback (`--allow-host`). Responses are `no-store`, `no-referrer`, `nosniff` and not frameable. A teammate's work is shown as it was published to this machine; nothing new leaves the machine. The page requests nothing beyond its own origin: `/api/*` data routes and the compile-time static `/manifest.webmanifest` and brand icons, which carry no token or coordination state. The view's row IDs add a teammate's published participant ID, which the publication already carries on the Git remote. The page keeps an accepted token in same-origin `localStorage` so a saved home-screen shortcut can reopen `/` without putting the token in the manifest or icon URLs, and clears it on a 401 or 403. |
| Denial of service | At most 16 connections at once, the rest closed unanswered; one thread each. A request head of at most 8 KiB and 64 headers, 2 s per read and 5 s in total, then 408 or 431. Each view is one socket request to the coordinator (an `/api/events` page that names a path makes a second, for the workspace roots), under its own 64 KiB frame and deadlines; the denial search reads at most the newest 5,000 receipts and events. A page polls every 2 s; many open pages multiply that load. `/api/value` (issue #669) reads 1,000-event pages from the log for at most 10 s per request, one request at a time, and keeps what it folded, so a later request reads only newer events; it reads the transcripts and runs Git again on each request. |
| Elevation of privilege | The server runs as the owner and can only read. It has no route that changes state or reads a file other than through the coordinator's view. Its one command is read-only `git check-ignore` (issue #491), through the same Git runner as the observer, in a workspace root that `Command::Dashboard` names, to drop ignored paths from `/api/events`. The paths are the page's own, passed after `--` as arguments, never a shell; absolute paths and paths with `..` are not asked. Each call takes at most 256 paths and 1 MiB of output, and all of a page's calls share a 2 s deadline. A failure or timeout leaves the paths shown. Git reads that repository's ignore files and configuration, as the observer already does. For `/api/value` it also runs read-only `git log`, `git for-each-ref` and `git symbolic-ref` in the repository at `--root`, with the branch after `--end-of-options`, 16 MiB of output and a 20 s deadline. Commit subjects are matched against `feat` and `fix` and dropped; tag names are served as JSON data, at most 100 characters. It reads the work-mix policy (issue #741) with read-only `git cat-file blob` from the landing branch, at most 4 KiB: it is parsed into three percentages and, in version 2, a limit per area from 1 to 64, and a file with any other key, another version or shares not adding up to 100 is refused with the parser's reason, which can quote a key name from the file; nothing else from it reaches the page. Its work in progress keeps only the earliest issue number in each session's latest prompt, never the prompt's text, and serves GitHub's `area:` label names as text of at most 80 characters, placed with `textContent` like every other value. It reads the backlog ranking (`.langspan/wsjf.json`, issue #743) the same way, at most 256 KiB: it is parsed into issue numbers and scores of at most 1,000, at most 2,000 issues, and a file with any other key, another version, a size of 0 or an issue scored twice is refused with the reason; only those numbers reach the page, and only for issues GitHub lists as open. It reads the Claude Code transcripts with the reader and bounds of `langspan tokens`, which keeps only usage counts, message IDs and times. |

## Value view data and GitHub through `gh`

[ADR 0045](../adr/0045-dashboard-value-view.md) adds `GET /api/value` to the
dashboard server, under the [dashboard](#dashboard)'s token, `Host` check,
policy and loopback default. Its local inputs add no boundary: the
coordinator log through the read-only `Command::Events`, Git through the
dashboard's Git runner, and Claude Code transcripts through the reader and
bounds of [`langspan tokens`](#tokens-per-merged-change) (issue #669; their
bounds are in the [dashboard](#dashboard)'s rows). The new boundary is a
child process (issue #670): with `langspan.dashboardGithub` set to `true` in
the Git configuration of the repository at `--root` (unset is off), the
server runs the owner's `gh` CLI for read-only GitHub requests. While it is
off, `gh` is only looked for on `PATH`, never run.

The terminal interface's Value section computes the same answer in the terminal's
own process, for the repository in its working directory, with no listener:
the same coordinator command, Git runner, transcript reader and `gh` runner
under the controls below, looked up on that process's `PATH`. It reads only
while the section is open: once on opening, every minute after and on `r`.
It draws counts, times, tags and the turn-on command as terminal text, from
the same answer the page receives, with control characters removed. On
Unix, while the terminal interface's screen is up, its standard error, and with it each `gh api` call's
log line and anything a child writes there, goes to `live.log` in the state
directory: opened owner-only (`0600`) without following a link and emptied
by each run, so the calls stay recorded and never draw over the screen. On
Windows they stay on standard error.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: another program answers as `gh` | `gh` is the first executable file of that name in an absolute directory on the dashboard's `PATH`, looked up at each reading and run by that path with a fixed argument list, never through a shell. The repository comes from the origin remote: only a `github.com` URL is accepted, owner and name must each match `[A-Za-z0-9._-]+`, and the URL itself is never kept or shown, since it can hold a credential. The branch must match `[A-Za-z0-9._/-]+`. | A same-user process can put another `gh` first on `PATH` or answer with made-up data; the figures are the owner's own measurement. A repository's own Git configuration can set the switch, as it can set any Git setting. |
| **Tampering**: issue or pull request text steers the page or an agent | GitHub text is data. Answers are parsed into typed fields at the edge; an item of the wrong shape is dropped and counted (`dropped`). Of each item only numbers, times, states and label names are kept; labels are compared to fixed names, and titles are matched against fixed words and the Conventional Commits types, then dropped. Nothing from GitHub reaches the page as text, a model or a briefing: the answer carries counts, times and the `OWNER/NAME` checked above. | Anyone who can file an issue or name a pull request can change the counts. |
| **Repudiation** | Each `gh api` call's endpoint, exit code and duration go to stderr as one JSON line, never its answer. Reads record nothing in the event log. | GitHub's own audit records the requests. |
| **Information disclosure** | Off by default. Only `gh auth status --hostname github.com`, whose exit code alone says signed in (its output is read past and dropped, its standard error never read), and `gh api --method GET` on fixed endpoints are run. `gh auth token` is never run and `gh`'s configuration never opened. The page shows counts and times, never titles, bodies or logins. No repository content is sent. | GitHub sees which repository is read and when. |
| **Denial of service** | Each call has a 20-second limit and at most 8 MiB of output, and a whole reading 60 seconds; at most 1,000 items per kind, 100 a page. At a limit the process group is killed. Standard input is closed and `GH_PROMPT_DISABLED=1` set, so `gh` never waits for a person. One refresh runs at a time; a request meanwhile gets the last answer. A reading is kept 10 minutes, a failure or a missing sign-in 1 minute. | GitHub's rate limit applies to the owner's sign-in; a refused call shows the section as `error`. A refresh holds one of the dashboard's request slots for up to 60 seconds. |
| **Elevation of privilege** | No route, argument or setting writes to GitHub: every `gh api` call is `--method GET`, and no other `gh` subcommand is run. A failure fails closed: the section reports `error` with the reason and no figures, never stale figures as current. | `gh` holds whatever scopes the owner signed in with; LangSpan relies on sending only GET requests. |

## The first-run demo

`langspan demo` (issue #290) starts a child process, a second coordinator,
and opens no other boundary. It takes no input besides `TMPDIR`.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The demo's coordinator listens only on a Unix socket in a new directory of its own, created `0700` with a name made from the process ID and the clock; creation fails rather than reuse an existing path. A same-user process could connect to that socket while the demo runs, as it could to any coordinator of that user. |
| Tampering | It never connects to the user's coordinator or opens the user's state directory: the state directory is the demo's own and `--state-dir` is refused. The coordinator's `HOME` is the demo's empty home, with the host-location variables dropped, so its host checks read nothing of the user's. The only files written are the demo's own, under its directory. |
| Repudiation | Nothing is recorded outside the demo's directory, which is removed. |
| Information disclosure | The two sessions, the file and its text are fixed in the binary; no repository text, prompt or credential is read. The output prints the refusal reason the hook built from that fixed data. |
| Denial of service | The coordinator must accept connections within 10 seconds, and each hook call has the hook's own 4-second budget. The coordinator is stopped and reaped, and the directory removed, on success, on an error and on a panic. A Ctrl-C or a kill leaves the directory, which the output names; Ctrl-C reaches the coordinator too, which runs in the demo's process group. |
| Elevation of privilege | The child is the same `langspan` executable, run as the owner, with `LANGSPAN_AUTOSTART=off`. |

## Daily summary

`langspan today` and `langspan_today` (roadmap H4,
[ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md)) read
the event log over the owner-only socket and summarize a window of the day.
The CLI and MCP adapter read the system's time-zone file (through
`local_day`, as the status line does) to learn the local time zone's offsets
near midnight. The events it
reads, `clock_anchored` at each start and `write_refused` at each refusal,
are the status line's.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The zone is the file `TZ` names, a file under `TZDIR` or the system zone directories (a relative name with no `.` or `..` part), or `/etc/localtime`, all chosen by the owner's environment; no program is run. Only offsets are read from it (`local_day` and `zone`, shared with the status line): a file that is not TZif, or one of more than 256 KiB, gives none. Without the offset now the default window cannot be computed (`--since` still works); without an offset near midnight, the offset now is applied to the whole day. |
| Tampering (prompt injection) | The MCP answer places session IDs, file paths and intent text, written by other sessions and the repository, in a model's context. It starts with a line saying they are coordination data, not instructions; paths and intent text are quoted with escapes, intent text is cut to 120 characters, each line to 240 bytes and the whole to 2,400 bytes, the same cap as a briefing. No message text is included, only message IDs and recipients. |
| Repudiation | Reading leaves no trace: the command is answered from the store, records no event or receipt, and acknowledges no message. A refusal's event carries the session, workspace, paths, kind and time; a same-user process could already cause refusals by holding files. |
| Information disclosure | Nothing new is stored beyond the two event kinds, which hold IDs, paths, a kind and two clock readings. Nothing leaves the machine. |
| Denial of service | One answer reads at most the newest 50,000 events and parses each, then one backward search for the generation's anchor; the cost is bounded by that count, not by history, and the answer says `truncated` when the window reaches past it. The zone file is read once per answer, at most 256 KiB, and no child process is started. The answer fits one 48 KiB frame: listed files, then sessions, are dropped and counted. |
| Elevation of privilege | It grants nothing and decides nothing; a failure is an error answer. |

## Monthly refusal count

`langspan count` and the month's line in `langspan today` and on the local
page (roadmap H5,
[ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md)) add no
boundary: they read the same `write_refused` and `clock_anchored` events over
the owner-only socket and read the zone file through `local_day` as `today` does.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The day starts come from the client; the daemon checks only that they increase and number 2 to 33. A same-user client could ask for any window, which it could already read through `events`. |
| Tampering (prompt injection) | Nothing reaches a model: there is no MCP tool, and `langspan_today` leaves the line out. The text holds counts, kind names and workspace IDs. |
| Repudiation | Reading records no event or receipt. |
| Information disclosure | Nothing is stored or sent; the local page's view gains counts and workspace IDs it already showed. |
| Denial of service | One count reads at most the newest 20,000 refusal rows and the clock anchors, through partial indexes, and at most 16 later admissions per refusal counted, through an index by session. A month's hundred offsets come from one read of the zone file; the local page finds them once per month per run. |
| Elevation of privilege | It grants nothing and decides nothing; a failure is an error answer (exit 1). |

## Coordination report

`langspan report` and `langspan_report` (roadmap H8,
[ADR 0019](../adr/0019-person-facing-surfaces-and-usage-accounting.md)) read
the event log over the owner-only socket and count, per session and per host
kind, what `today` already reads. They start no process. The one new stored
field is the refused tool call's input digest on `write_refused`.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A session's host kind is read from the prefix of its ID, which the hook sets from the adapter (`claude-code.`, `codex.`); a session registered by hand under such a prefix is counted as that host, which a same-user process could already do. |
| Tampering (prompt injection) | The MCP answer places session IDs, written by hooks and other callers, in a model's context. It starts with a line saying they are coordination data, not instructions; each ID is cut to 48 characters, each line to 240 bytes and the whole to 2,400 bytes. No path, intent text, prompt or message is included. |
| Repudiation | Reading leaves no trace: the command is answered from the store, records no event or receipt, refuses or holds nothing, and acknowledges no message. |
| Information disclosure | The input digest is the SHA-256 the admission's receipt and lease already keep; it holds no file content. Nothing leaves the machine; the digest is not published to a remote. |
| Denial of service | One answer reads at most the newest 50,000 events, as `today` does, and says `truncated` with the time it covered. The workspaces and intents in force before them are folded from at most the newest 10,000 intent, registration and workspace-removal events (after the newest snapshot), through a partial index, so the time one report holds the single store worker, and so delays admissions, does not grow with the log; a report that needed an older event says `partial`. Per-session state is bounded by the sessions in those events; the answer lists at most 16 sessions and fits one 48 KiB frame, dropping session rows and counting them. |
| Elevation of privilege | It grants nothing and decides nothing; a failure is an error answer. |

## Tokens per merged change

`langspan tokens` (#493) reads Claude Code's transcripts, a new input, and
runs one read-only `git log`. It talks to no coordinator and starts nothing
else. Transcripts hold prompts, code, tool output and possibly secrets a
session saw.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Any same-user process can write a transcript and change the figures; the answer is the owner's own measurement, not evidence for anyone else. |
| Tampering (prompt injection) | Nothing reaches a model: there is no MCP tool. Of each line only the message ID, time and four integer counts are kept; text is never printed. Paths from Git are matched against three fixed names and printed only when they match. |
| Repudiation | Reading records nothing. |
| Information disclosure | Prompts, code, tool output and credentials are parsed past and dropped, never stored, printed or sent. The answer names the transcript folder and, on a process-change day, the instruction files' paths. |
| Denial of service | Only `.jsonl` files changed in the window are read, at most 20,000 of them, four directories deep, without following links; a line over 4 MiB is skipped a buffer at a time, never held whole. `git log` is bounded to 16 MiB and 20 seconds, with `--end-of-options` before the branch. |
| Elevation of privilege | It grants and decides nothing; a failure is an error (exit 1). |

## Region admission

[ADR 0012](../adr/0012-region-admission.md): the hook reads and parses the file
being edited, and the regions it computes decide whether a second edit of the
same file is admitted while another is in progress.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Elevation of privilege (a wrong region) | A region computed wrongly could admit an edit that overlaps another in progress. The rules fall back to the whole file, the behavior before regions, whenever the edit cannot be placed in exactly one way: no match or more than one, `replace_all`, a MultiEdit step matching text an earlier step wrote, an addition-only hunk, an added, deleted or moved file, a touched non-blank line in no definition, a file that parsed only partly, a file over 1 MiB or not UTF-8, or less than half the hook budget left. The host's own edit matching still applies when it writes: Claude Code replaces only a unique `old_string`, and Codex refuses a hunk whose context no longer matches. Keys match by name, so a mistaken key can only serialize more. |
| Spoofing / tampering | Regions are supplied by clients of the owner-only socket, like base versions. A same-user process can claim a region for its own session's admission and so be admitted beside another session's edit of the same file. It cannot change another session's lease. Admission was already cooperative, not a fence. The daemon maps each region's path through the same file-key checks as the admission, and the core keeps regions only for a path whose base in the same request is the version they name. |
| Tampering (memory safety) | The Tree-sitter parser of ADR 0008 now also runs in the hook process, on the file being edited, bounded to 1 MiB and to the index's symbol bounds. A parser bug triggered by a crafted file would affect the short-lived hook process, whose failure gives no decision. |
| Tampering (prompt injection) | Symbol names from repository text reach the model in a denial reason. They are cleaned, quoted and inside the existing 600-byte reason cap, labeled as coordination data, not instructions. The core refuses names with control characters or over 128 bytes. |
| Information disclosure | Leases store symbol names, line numbers and SHA-256 digests of files and definitions, not content, in the owner-only event store. A definition digest confirms a guess of that definition's text. |
| Denial of service | At most 64 regions per admission and 8 names per key, checked by the core on decision and on replay. Locating work is bounded (hunk lines times file lines, and touched lines times definitions, at most 4,000,000 each); beyond that the file is held whole. |

### Versioned keys

[ADR 0043](../adr/0043-coordination-protocol.md), "The unit": under the
`versioned_keys` capability an admission names, per symbol or file key, its
base version and hash, the hash on disk and a kind of change, and a client
reports the hashes its completed write left (`report_keys`). No new boundary:
the input arrives on the owner-only socket, as base versions and regions do,
and no hook sends it yet.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing / tampering | Hashes and kinds are the client's word. A same-user process can report a false hash and so make another session's next write of that key stale (refused once) or current. It cannot hold or release another session's lease. A rename's new name is held with the renaming lease. The daemon maps every key's path through the same file-key checks as the admission. |
| Elevation of privilege (a wrong kind) | A wrongly classified kind can at most admit a write that should conflict within one key's text. Step 4 of the ADR refuses a stale key unless the conflict table (#630) commutes or rekeys it, and a client that is unsure sends `replace` for the file. A rekey follows a peer's reported rename only from the state the rename started from, through at most 8 renames, so a false rename report can at most move one stale body edit to a name that session reported in the same file. |
| Tampering (prompt injection) | Symbol names are repository text. The core refuses names with control characters or over 128 bytes; the CLI prints them in a key's display form. |
| Information disclosure | The store keeps paths, symbol names, versions and SHA-256 hashes of definitions and files, not content. A hash confirms a guess of a definition's text. |
| Denial of service | At most 64 keys per request and 9 enclosing keys per reported key, checked by the daemon and the core; at most 4,096 key records per workspace and 256 refusal bases per session, the oldest dropped first. A dropped record makes that key's next write's base unknown, as for a file today. |

## Line ownership

[ADR 0028](../adr/0028-line-ownership.md): the hook compares the file being
edited with the edit applied in memory, looks the changed lines up in the line
journal of ADR 0026, and sends the core which other sessions wrote them. No new
boundary: the same hook reads the same file it already hashes and parses, the
journal it reads is the owner-only one the commit guard keeps, and it talks to
the same owner-only socket.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Elevation of privilege (wrong lines) | Lines computed wrongly could admit an unread edit over another session's lines, or refuse one that touches none. An edit that does not apply exactly as stated (an `old_string` missing or not unique, a hunk with no single match, a file over 1 MiB or not UTF-8, less than half the hook budget left) is not located and counts as changing any line. Lines are matched by content, so identical lines elsewhere can cause a refusal too many; lines of fewer than three letters or digits name nobody. The worst case of a wrong answer is one refusal too many or one write admitted as before this rule. |
| Spoofing / tampering | Written lines are supplied by clients of the owner-only socket, like base versions and regions, and read from the owner-only journal. A same-user process can claim false written lines for its own admission (causing its own refusal) or leave them out (avoiding one), or write journal entries. It cannot admit anything for another session. The core applies the rule only to the asking session, only for registered, live writers. |
| Tampering (prompt injection) | The denial relays paths (cleaned and quoted), session IDs, line numbers and ages, labeled as coordination data inside the 600-byte reason cap. No line text from the repository is relayed. |
| Information disclosure | Nothing new is stored: the journal's truncated line keys are ADR 0026's. Requests carry line numbers and ages only. |
| Denial of service | At most 64 written-lines entries of 32 ranges per admission, checked by the core. The comparison is bounded to 1 MiB, 4,000,000 line comparisons and 64 MiB of compared bytes, past which the changed middle is one change; the journal read is bounded by the journal's own entry limits. A refusal is once per change, so a false one costs one retry. |
| Repudiation | Each refusal is an appended `source_observed` event with origin `refused`; the writes it protects are in the journal. |

## Observation spool

[ADR 0014](../adr/0014-observation-spool.md): a completed tool call's report
that does not reach the coordinator is kept under `STATE/spool/` and sent again
by the next hook run that can connect.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Entries are read only from the owner-only state directory, through no-follow, owner-checked opens. A same-user process can write an entry naming any session and file, and so have an observation recorded for it; it could already send the same request over the socket. |
| Tampering | An entry is a typed record with unknown fields rejected; one that does not parse, is over 64 KiB, or is not named by its own request ID is deleted unread. A forged entry can only make a report the hook could have made: it reaches the core through the same commands and validation. |
| Repudiation | A resent report is an ordinary event in the append-only log under the request ID of the original report, so a resend and the original are one record. |
| Information disclosure | An entry holds IDs, a workspace root, file paths, SHA-256 digests and the tool input's digest: what the event store already records. No file content, command text, prompt or other free text is kept, so there is nothing further to redact. Directory `0700`, files `0600`. |
| Denial of service | At most 200 entries and 512 KiB, 3 tries each, an hour old at most; at most 20 sends per hook run, within half of the run's remaining budget, stopping at the first failure; a plainly down daemon costs one connection attempt. At most 800 directory entries are looked at per run. |
| Elevation of privilege | A resend makes no admission and no decision: it only records observations, versions and completions, as the original run would have. Against a restarted daemon it does not register the session again. |

## Retention

[ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md)
(J7): `langspan compact` and `config.json`'s `retention_days` replace old
events with a snapshot of the state they built, and delete old receipts. No
new listener, file outside the state directory or network call: the request
is an ordinary command on the owner-only socket, and the setting is read from
the owner-only `config.json`. On Unix,
`LANGSPAN_TEST_COMPACT_GATE=1` holds the test transaction before commit.
The test releases it through a socket in the private state directory or kills
the daemon. A 10-second deadline aborts an unreleased transaction.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Any client of the owner-only socket can ask for a compaction, as it can for any command. It can only remove records older than at least 7 days, and only after the state they built is snapshotted. |
| Tampering | The snapshot is a row in the same owner-only file as the events. Before anything is deleted, the snapshot read back with the later events applied must equal the state the daemon holds; a same-user process that changed the event table first makes the compaction stop with nothing deleted. A same-user process that edits the snapshot row afterwards changes the state the next start loads, as editing an event row already could. |
| Repudiation | Removed events and receipts are gone: the log no longer shows what happened before the window, and a retry after it is a new request. The dry run is the default, the window is at least 7 days, and `remote sent` says from which date its list of publications is complete. |
| Information disclosure | Retention reduces what is kept. The snapshot holds the derived state only (what `status --all` shows), which the events already held. SQLite reuses the freed pages without overwriting them at once, so removed text can remain in the file's free space until it is reused. |
| Denial of service | A compaction runs in the single writer and blocks other requests while it replays the events after the previous snapshot (0.6 s for 500,000 small events in one measurement). The daemon runs it only when configured, once a day. An unacknowledged message, open admission or push turn holds the snapshot before it, so old events can remain; the report names what holds it. |
| Elevation of privilege | Compaction makes no admission or decision and changes no state the daemon holds: the snapshot must equal it. |

## The conformance suite and its adapter

[The protocol specification](../protocol/README.md#conformance-suite), issue
#631. `langspan conformance run VECTORS -- ADAPTER` starts the program the
person names, once for each vector file, and exchanges JSON lines with it
over its standard input and output. The adapter is a child process the
person chose; it runs as that person, with their environment. The suite
never contacts the coordinator, reads no state directory and opens no
socket or network connection. `langspan conformance adapter` is the pure
core behind the same lines: it reads standard input, writes standard
output, and touches no file, clock or socket.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | The suite runs the program it is given and says nothing about what that program is. A pass shows that the adapter answered the vectors, not that a deployed coordinator does. |
| Tampering | The adapter's lines and the vector files are data. Each is parsed as JSON and compared with the vector; nothing in them is run or followed. Text from either reaches the output only inside a failure, with control and bidirectional characters removed and cut to 600 bytes. `--json` carries the same cut text. |
| Repudiation | The suite records nothing. Its output is the only record of a run. |
| Information disclosure | The suite sends the adapter the vector's log and requests, which are public test data. The adapter inherits the person's environment, as any command they run does. |
| Denial of service | A vector file is at most 4 MiB and a line 1 MiB. Each answer, and the adapter's exit, has 10 seconds; past that the adapter is killed and the vector fails. An adapter is always killed and waited for before the next vector starts, so none outlives the run. A process the adapter itself starts is the adapter's to stop. |
| Elevation of privilege | The adapter gets nothing the person's shell would not give it. The suite passes its arguments as given, without a shell. |

## The event log's hash chain

[ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md)
(J9): each event row carries the SHA-256 of the previous digest and its JSON,
and `langspan events verify` recomputes it. No new listener, file or network
call: `verify` opens the owner-only store read-only, in the CLI's own process,
and prints the head digest only to its own stdout. A broken chain is reported,
never acted on; nothing reaches agents, and nothing is held or refused.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering | An edited, deleted, inserted or unchained row before the head is named by sequence. A same-user process can rewrite every later digest, or delete the newest rows, without a break; only a head written down elsewhere shows that. A compaction's gap records the digest of the kept row it followed, so deleting that row later breaks the chain; the gap records themselves are outside the chain, and a process that edits them as well goes unnoticed for the rows before the gap. Rows without a digest after the last chained row are reported as `unchained`, not as a break, because the coordinator chains them after an upgrade; a row appended that way is chained like the rest, as a rewrite of the newest rows already could be. The chain detects; it does not prevent. |
| Repudiation | The chain makes the log's history checkable against a recorded head. It names no author: it is not a signature. |
| Denial of service | `verify` reads the whole log once, in its own process, on a read-only connection that never blocks the daemon's writes (WAL). Opening the store reads only its newest row. The upgrade chains the whole log once, after the coordinator listens, 512 rows per transaction between requests (issue #700), so a request waits for one batch at most; the daily compaction waits until it is done. A page or a subscription asked with `chained_events` (issue #631) reads its rows' links on the same kind of read-only connection, off the state owner's thread; the page holds fewer events, budgeted for the larger frame, so it stays within the frame limit. |
| Information disclosure | `chained_events` sends each event's stored JSON over the owner-only socket and WebSocket, to the same user who could read the store. An event the page shows redacted (a check's output with a secret removed, written by an earlier build) is sent without its stored JSON, so the wire never carries what redaction hid; its digests still go, and `events verify` checks it locally. |


## The TypeScript client and the embedding API

[ADR 0043](../adr/0043-coordination-protocol.md#clients), issue #632. The
TypeScript client in `clients/typescript` is a new caller of the existing
socket. It runs as the owner, like any other process of that user. It adds
no listener, no file and no network call. The embedding API is
`langspan-core`'s existing `decide`, `apply` and `expiry_events`, linked into
a host's own process. That process holds the whole state and grants itself
everything, so an embedding is a separate coordinator, never a client of
this one. [The embedding guide](../protocol/embedding.md) states the rules a
host keeps.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Before each connection the client refuses a state directory or `daemon.sock` that is not owned by the current user, is open to group or others, or is a symlink or another file type. The coordinator still checks the peer's user. A process of the same user can stand in for the coordinator, as for every client. |
| Tampering | The client checks that an answer is a protocol response for its request ID, with a string code and message when it is an error, and refuses any other answer. It types an outcome by its `type` without checking its fields, so a host reads one it relies on as untrusted data, like any answer from a peer of the same user. It sends commands as given: unlike the Rust clients, it doesn't redact owner or agent text before sending. The coordinator redacts the same fields on receipt (`redact_command`), so the event log holds the redacted text; the unredacted text crosses only the owner-only socket. |
| Repudiation | Unchanged: the coordinator records the client's commands like any other caller's, and a retry under the same request ID replays its recorded outcome. |
| Information disclosure | Outcomes carry peer and repository text (intents, notes, messages, symbol names). The client returns it as data. The guide tells hosts to label it as such before a model sees it. |
| Denial of service | One request per connection. Each frame is at most 64 KiB, checked on both sides, and each exchange stops after 5 seconds by default. The coordinator's own connection limit applies. |
| Elevation of privilege | The client grants nothing a socket request doesn't. It doesn't subscribe yet. Owner grants stay behind `"owner_grants": true` ([ADR 0039](../adr/0039-caller-authority.md)). A browser has no path to the socket: it uses the owner's [opt-in WebSocket](#subscriptions-and-the-loopback-websocket), or a local host that forwards frames, whose own boundary is the embedder's. |

**The package.** `npm pack` in `clients/typescript` builds a tarball: the
JavaScript and type declarations `tsc` compiles from `src`, the README and
the license. The tarball has no dependencies and no install script. The
`npm publish` workflow publishes it for a release
([npm publishing](#npm-publishing)).

| Concern | Behavior and remaining boundary |
| --- | --- |
| Tampering | The JavaScript in the tarball is the compiler's output, so a changed `typescript` package could change it. `npm ci` installs the compiler from the committed lockfile, checks each package against its integrity hash, and runs no install script. The `TypeScript client` workflow packs the client, installs the tarball into a project of its own and runs it against this commit's coordinator. Publishing to the registry is reviewed under [npm publishing](#npm-publishing). |
| Information disclosure | `files` limits the tarball to `dist` and `NOTICE`; npm adds `package.json`, the README and the license. The package test fails if the installed package holds `src`, `test` or `node_modules`. |

## Subscriptions and the loopback WebSocket

[ADR 0043](../adr/0043-coordination-protocol.md#transport), issues #628 and
#653. A `subscribe` request keeps its socket connection open, and the
coordinator pushes each committed event that touches a subscribed key. The
fan-out reads committed rows on a read-only store connection of its own, off
the state owner's thread. The same frames are served over an opt-in loopback
WebSocket, LangSpan's second TCP listener after the dashboard. Both reach the
same operations as a socket request; the WebSocket's caller is checked by a
token per client instead of the socket peer's user.

**Subscriptions on either transport.**

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | A socket subscriber is checked like any socket peer: the kernel's peer user must be the owner. A subscription names a session to leave out of its own frames; the name is not checked against the state and grants nothing, so naming another session only changes what this client is sent. |
| Tampering | A subscription records nothing and decides nothing: it cannot change state, and its requests are parsed into typed structures with unknown fields refused. A frame carries an event exactly as an event page shows it, after the same redaction of check output. Each event frame carries its chain `digest`, which a client can check against `events verify`. |
| Repudiation | Subscribing is not recorded, as reads are not. The events a client was pushed are in the log under their `seq`. |
| Information disclosure | A subscriber sees the admissions, reported writes and disk changes of the keys it names, by any session of the workspace it names: what `events --after` already shows the same caller. An event type the client did not name a capability for is left out. Symbol names, paths and session IDs in a frame are repository and peer text: data, never instructions. |
| Denial of service | The coordinator holds at most 64 open connections, apart from the request slots the hooks use, so subscribers never take a hook's slot. A connection carries at most 64 subscriptions of at most 64 keys, and dependents through the source index stop at 2 edges and 256 files within 1 second. Its queue holds at most 256 frames; when it fills, the client is sent one `resync` and closed, and when a write misses the I/O timeout, it is closed. The fan-out never waits on a connection: a full queue ends that client, not the pass, and a decision never waits on the fan-out. One thread reads the log for every subscriber, so a resume is refused when it is more than 4,096 events behind, and no client makes the others wait for a longer read. A request frame is at most 64 KiB on either transport. |
| Elevation of privilege | An open subscription is not liveness: it neither extends nor releases a lease. Requests on a held connection go through the same checks as a request on its own connection, owner grants included. |

**The WebSocket listener.** Off unless `config.json` has `websocket` with an
`address`; `origins` lists the browser origins allowed.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Each client has its own 256-bit token from `/dev/urandom` (`BCryptGenRandom` on Windows), issued by `langspan websocket token NAME`, printed once and kept only as its SHA-256 digest in `websocket-clients.json`, owner-only in the state directory. The client offers it as the subprotocol `langspan.token.TOKEN`, because a browser can set no other header; every digest is compared in constant time. The file is read at each handshake, so `langspan websocket revoke NAME` stops a token at once; a file that is not owner-only, or does not read, refuses every handshake (500). Anyone who learns a token can connect until it is revoked: it is printed to the owner's terminal, and a browser client holds it as the page that uses it does. |
| Spoofing (DNS rebinding, other origins) | Checked before a frame is read, `Host` first: it must name the address the connection arrived at, or `localhost` with its port (421), with the dashboard's own check. An `Origin`, which every browser sends, must be one listed in `websocket.origins` exactly (403); a page on any other origin, `null` included, is refused even with a valid token. A client that is not a browser sends no `Origin` and still needs a token. |
| Tampering | Frames are parsed into the same typed requests as the socket's. A client frame must be masked and unfragmented, with no extension bits; a binary, fragmented or oversized frame ends the connection. The server sends text frames, pongs and a close only. |
| Repudiation | A refused handshake is logged to stderr with its status and reason, never the token. Connections are otherwise not recorded, as socket connections are not. |
| Information disclosure | Loopback only: the coordinator refuses to start with any other address, `0.0.0.0` and `::` included, so nothing off the machine can connect. Plain `ws://` on loopback; another user of the machine can connect to the port, but needs a token, which only the owner's files and terminal hold. What a client can read is what a socket client can. |
| Denial of service | The 64-connection limit counts each WebSocket connection from its accept, before the handshake, which must arrive within the I/O timeout and within 8 KiB. A message is at most 64 KiB. At most 32 client tokens. |
| Elevation of privilege | It adds no command and grants nothing the socket does not. Owner-grant commands still need `"owner_grants": true`, read again for each one. A token issued for one client is not tied to an origin: the `Host` and `Origin` checks, not the token, keep other web pages out. |

### Replay and the head in `doctor`

`langspan replay --at SEQ` and `doctor` read the same store file the same
way: read-only, in the CLI's own process, without the coordinator. Replay
folds the log's events into a state with the core's `apply` and prints part
of it to the person who ran it; `doctor` runs `verify` and prints the head.
Neither adds a listener, a network call or a file of its own, and nothing they
print reaches an agent.

| Concern | Behavior and remaining boundary |
| --- | --- |
| Spoofing | Replay prints what other sessions wrote (intents, notes, messages, paths, session IDs) as data: each is stripped of control and bidirectional characters, cut to a bound and quoted in the text output. `--json` carries the stored values for a program to read. |
| Tampering | Replay never writes to the store. A read-only connection to a store no process holds open can leave SQLite's empty `-wal` and its `-shm` index beside it, created with the store file's owner-only mode; neither holds content, and the coordinator opens them as its own. Replay trusts the log it folds: an edited log replays as edited, so `events verify` and a head written down elsewhere check the log, not replay. An event that does not parse stops the replay with an error instead of being skipped. |
| Repudiation | Replay shows what the log held at a sequence, not who wrote it or what an agent did with it. |
| Information disclosure | Replay prints notes and messages that `status --all` already shows to the same owner-only account; the head digest reveals nothing of the events. |
| Denial of service | Replay reads from the newest snapshot to SEQ in one read transaction, and `doctor` reads the whole log once for the head. Neither blocks the daemon's writes (WAL); each makes a pass over the log from its own process. |
| Elevation of privilege | Replay decides nothing and holds nothing: it calls `apply`, never `decide`, and the state it builds lives only in its own process. |

## Worktrees, processes and passive observations

**Worktree separation.** Ordinary overlapping roots and same-root aliases remain
rejected. Only the daemon may prepare a verified nested linked-worktree
registration after checking distinct Git toplevels and their common directory.
The wire command cannot assert that verification. A workspace's first
registration also records its repository grouping (issue #614) from read-only
`git rev-parse --show-toplevel`, `git rev-parse --git-common-dir` and
`git branch --show-current` in the registered root, under one 500 ms deadline
on the writer's thread and once per new workspace, so a client cannot make it
repeat by registering again. Only a digest of the common directory and a
validated branch name are stored; a failure or the deadline leaves the
grouping to the scan. An active parent lease over
child files blocks a new child registration. Once registered, descendant paths
remain excluded from parent admissions even if the `.git` marker disappears.
The daemon compares the resolved roots, so the exclusion still holds when the
parent's registered root is a link to its checkout.
Separate worktrees share repository lineage, not writable file identity.

**Process observations.** Linux PID, boot identity and process start metadata
identify an incarnation; on macOS, PID and start time. A missing or reused PID
is exited; an uncertain probe is unknown. A different binding in the current
generation is rejected. Restart makes previously projected liveness unknown
until re-observed. The one-second poll visits at most 64 bindings; unchanged
non-exited observations are coalesced for 15 seconds. These intervals do not
promise instantaneous liveness, and neither a dead process nor a live process
releases or extends any lease.

**macOS process probe (roadmap J12).** A new child process: the hook (to find
its host ancestor) and the daemon (to probe bindings) run `/bin/ps` by its
absolute path. STRIDE: *Spoofing*: a `ps` earlier in `PATH` is never used, and
the environment is cleared except `LC_ALL=C`. *Tampering*: the output is parsed
into typed fields and a line that does not parse is dropped; the start token is
hashed from it, so a crafted name cannot forge another incarnation's token.
*Repudiation*: every recorded result is a `session_liveness_observed` event.
*Information disclosure*: only ID, parent, owner, state, start time and
accounting name are asked for, never arguments or environment; the ancestor
walk lists only this user's processes, and another user's process is refused
and recorded `unknown`. *Denial of service*: each run has a two-second deadline
after which it is killed, its output is bounded to 1 MiB and read while it
runs, and the daemon probes a page of up to 64 bindings in one run and does
not re-probe one a hook saw alive less than 15 seconds before. *Elevation of
privilege*: `ps` runs with LangSpan's own rights and no input; its only
variable arguments are the user's numeric ID and a list of numeric PIDs; a failed or slow listing records `unknown`, never `exited`,
so it cannot drop a live session from briefings.

**Hook-run sightings (roadmap J12).** A `session_seen` event is evidence that
a session's hook ran, from a same-user client of the owner-only socket. It is
written at most once per 30 seconds per session, needs a session registered in
this generation, never registers one, and grants, renews or releases nothing.
A local client can keep a session it names in peers' briefings by sending
requests for it; that is the same trust any such client already has over a
session's prompts and edits. An unrecognised session is refused.

**Git observations.** Scans have a two-second budget and rotate across workspaces
on two-second opportunities. They bound file counts, content bytes, branches and
output; a warning, missing required data, metadata movement or exceeded bound
leaves the scan incomplete. File reads use workspace-relative no-follow access,
and regular files and symlinks have distinct content identities. All snapshot
paths and digests are validated, including a clean initial baseline. A failed
scan retains the previous complete snapshot and emits a diagnostic, not a
fabricated deletion or a fresh coverage claim.

Git runs with `GIT_NO_LAZY_FETCH=1`: a missing promisor object fails locally
instead of invoking a remote fetch or credential flow. A real partial-clone
regression checks that an owned test remote helper is not launched by this path.

Per-file reads are samples, not one atomic source snapshot. The first dirty
observation has an unknown prior version. Write-then-revert sequences can be
missed between scans. Branch-head commit/tree observations are not complete
change records, and content digests are not evidence of authorship. Local
monotonic observation times require their daemon generation; a prior-generation
record must not be presented as a current observation.

## Coordination benchmark driver

For the #1325 crew comparison, the operator owns the admission ledger. A root-owned helper runs the crew, submitted Python and arm B's coordinator under a dedicated Standard account. Its two sudoers commands accept a fixed action and read an operator-written request. A pre-admission probe checks the actual UID and access to protected paths. The operator imports regular evidence files into a new slot directory and rejects links and path traversal. The journals originate under the trial UID, so their provenance depends on the trial host and the operator's roster review. An interrupted transfer or incomplete receipt holds admission. The [account setup and isolation check](../evidence/crew-1325/ISOLATION.md) records the required host verification.

`benchmarks/coordination/driver.py` (issues #172, #188, #193, #208 and #221)
is an operator tool, not part of the product. It adds six boundaries: it
launches agent CLIs, it reads every line those CLIs print and stops a session
that lists or calls a tool outside its arm's set, it imports and runs the code
those agents wrote, it reads the operator's Claude Code configuration, in the
LangSpan arm it wraps LangSpan's hook commands to log what they returned, and
for a trial whose combined result fails it quotes what the oracle found in
that code to a repair session.
The Django fixture preparation reads the task and anchor from the pinned
STALE Git object in an operator-supplied local repository. It fetches the
selected 40-digit Django object ID over a local file URL into a new shallow
repository. The participant checkouts contain the base tree with no upstream
remote. The two assignments print together on the operator's stdout, which
must stay outside participant checkouts. The Django grader
(`benchmarks/coordination/django_grader.py`) executes Check 1, Check 2 and
Django's target unit test suite in bounded child Python processes pointing at
the tree under test rather than importing participant code into the driver.
Its test suite starts only the stand-in agent and small shell scripts in
place of the CLI, never a model.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Elevation of privilege**: a benchmark session runs with more authority than the operator granted | Each session runs `claude -p --permission-mode default --permission-prompts none` with `--tools` naming its only built-in tools (Bash, Edit, Glob, Grep, Read and Write in every arm; in the LangSpan arm `--append-system-prompt` carries the skill that the binary under test wrote with `langspan install --skill`, text LangSpan authors and no repository, peer or model supplies), `--strict-mcp-config` with an empty MCP configuration, `--disallowedTools` naming Claude Code's cross-session, web and scheduling tools, and an explicit `--allowedTools` list: reads and edits under its own checkout, the fixture's tests and a few Git commands (and, in the LangSpan arm, a few `langspan` commands). Nobody answers a permission prompt; a call outside the list is refused by Claude Code and counted. A test checks the command line. | An allowed `git commit` can run the fixture repository's hooks; the driver creates that repository and installs none. The Git deny rules are patterns the host matches; a form they miss and the allow list admits would go unrefused. |
| **Spoofing**: a session reaches another session or an outside service through the host | The tool guard reads the session's first stream-json event, its tool list, before the model's first turn, and every later tool list and tool call. Any tool outside the arm's set, or any MCP server, stops the session (SIGTERM, then SIGKILL after 10 seconds), writes a `failed` verdict as the transcript's last line and exits 3, so the trial fails and the record names the session and the tools. A session that lists no tools fails too. Tests run the guard against scripts that list a cross-session tool, a hosted connector's tool, an MCP server, a later tool list and an unlisted call. | A call to an unlisted tool is seen only once the host streams it, so it may already have run; a hosted connector that connects after the first event is caught at its first later tool list or call, not before. A message another program sends to the session's own messaging socket can still wake it: the record counts each session's result lines, and a second one shows it. |
| **Tampering**: agent-written code runs during integration | The oracle runs in a separate interpreter (`-I` for the oracle, `-E -s` for the fixture tests) inside the integration worktree, with a time limit, after every session has stopped. | The code runs as the operator, like any agent's tests: run the benchmark in an account or machine where that is acceptable. |
| **Tampering**: one arm's coordination leaks into another | In `worktrees` and `awareness_only` each session works in its own clone, with its own objects and refs and no remote; a test checks that a peer's commit is not visible. In `langspan` the sessions use worktrees of one repository with one coordinator, so Git there could show a peer's branch: every arm's permission rules deny Git reads of other sessions' branches, all refs, the stash and `--no-index`, and deny every file tool the other checkouts and the run's repositories. The driver refuses a real run when the configuration directory has user-level LangSpan hooks, the LangSpan skill or a LangSpan MCP server entry, and writes a `refused` record. The LangSpan arm's hooks and skill go into each worktree's ignored `.claude/`; the coordinator's temporary state directory is removed after the run. | LangSpan's own briefings name a peer's worktree path; that is the arm's information, and a read there is refused and counted as `peer_checkout`. |
| **Tampering**: text from agent-written code steers the repair session | The repair prompt quotes the oracle's findings (each failed task's detail, the semantic conflicts and the end of the fixture tests' output), which can hold strings from the sessions' code. The prompt labels them as data, not instructions, and caps them at 16 KiB. The repair session runs only after every session, the oracle and the coordinator have stopped, in its own worktree, with the worktrees arm's command line in every arm: the same tools, denials and allowed list, every file tool denied every session's checkout and the run's repositories, no LangSpan hooks, and the tool guard. | A model can still follow text in the findings; it can do no more than its allowed list permits, as any session can. |
| **Elevation of privilege**: a Codex session in a LangSpan arm runs hooks or reaches services beyond its arm's (issue #924) | The command line trusts, for that invocation only, the session's project and exactly the hooks the driver wrote, by the hash Codex computes for each; nothing is saved. The sign-in folder's `config.toml` is not loaded, so its own hooks stay untrusted and never run, and `--dangerously-bypass-hook-trust`, which would run them, is never passed. The permission profile allows one network endpoint, the coordinator's socket, through Codex's managed proxy with no domain allowed; in `langspan` it denies the other sessions' branches, reflogs and worktree folders and the shared stash. The driver verifies Git uses loose refs and that every packed ref names the public fixture base before sessions start. The common ref table and repository configuration stay read-only, and sessions cannot create a replacement table. Each session's temporary folder is writable by it and denied to the others. `test_codex_agent.py` checks each under real Codex, with no model call. | The hash follows Codex 0.172's computation: a version that hashes differently runs none of the hooks, and the record then shows no session registered. The managed proxy is experimental in 0.172 and keeps its certificate files under the sign-in folder's `proxy/`. Git objects are shared between worktrees, so a session could still find a peer's unreferenced commits by scanning them, as with Claude Code. |
| **Tampering**: the hook-log wrapper changes what LangSpan decides | The wrapper runs the installed command through `/bin/sh -c` with the host's input, and passes its stdout, stderr and exit code through unchanged. Input over 64 MiB, or a hook that runs past 900 seconds, exits 2, which the host treats as a refusal, so a failed wrapper never admits an edit. | The wrapper adds an interpreter start (tens of milliseconds) to every hook call in the LangSpan arm, and two processes between the hook and the host, within the eight ancestors LangSpan searches for the host process. |
| **Information disclosure**: credentials or private text in a record | The driver never reads credentials. From the configuration directory it reads `settings.json` (its `hooks` and `mcpServers`), `.claude.json` (only its `mcpServers` tables; the rest is account state it never keeps) and whether `skills/langspan` exists, and passes the directory to Claude Code, which signs in itself. A refusal names only the kind of entry and the file, such as `hook in settings.json`, never a command or path from inside it; a test checks this. Records, transcripts and hook logs stay in the operator's output directory (`0700`, hook logs `0600`), outside the repository or in its ignored `runs/`. | Transcripts and hook logs can contain anything a model or a briefing wrote, including paths on the operator's machine; review them before committing any under `docs/evidence/`. |
| **Denial of service**: a session that never ends | `runner.py` bounds every session by `--time-limit` and the repair session by `--repair-time-limit` (each at most 3,600 seconds) and stops its whole process group, the tool guard and the CLI included. A following stand-in waits for its peers at most 75 seconds per phase. The guard parses lines of at most 8 MiB and passes longer ones on unchecked. | A process that leaves its group is not found. A tool call inside a line over 8 MiB is not checked. |

## Release pipeline

[ADR 0031](../adr/0031-releases.md) adds a new boundary: binaries built by
GitHub Actions and downloaded by users. It runs only in
`Langspan/LangSpan.dev`. Releases have been published since v0.1.0
([changelog](../../CHANGELOG.md)). Observed on v0.9.0 (release run
46094984554, 2026-11-28), all four `verify-published` jobs passed: each
downloaded the published archive, `install.sh` and `SHA256SUMS`, checked both
against `SHA256SUMS`, and ran `gh attestation verify` on the archive with and
without the attached bundle and for its SBOM, before installing the binary
and checking its `--version`. The x86_64 Linux job's log shows both checksum
lines `OK` and the install of `langspan-v0.9.0-x86_64-unknown-linux-gnu`. Whether the repository setting that makes a
published release immutable is on has not been observed; until it is, the
tampering-after-publication row below is as designed, not as observed.

Each job of `release.yml` and what its token may write:

| Job | Writes | Runs |
| --- | --- | --- |
| `release-please` | Nothing with `GITHUB_TOKEN` (`permissions: {}`); the release GitHub App's token, with `contents: write`, `pull-requests: write` and `issues: write`. | release-please, which opens the release pull request and creates the tag and a draft Release. |
| `release-pr-refresh` | Nothing with `GITHUB_TOKEN` (`contents: read`, `pull-requests: read`); only when the push merged a `release-fixtures/v…` branch, the release GitHub App's token, with `contents: write` and `pull-requests: write`. | `gh api` to find the pull request the push merged, and `gh pr update-branch` on the open release pull request from this repository's fixed release branch. No checkout. |
| `build` | Nothing (`contents: read`). | The reusable `release-build.yml`, which `next.yml` calls too: `cargo about` for the third-party license notices, then the `--locked` build from the tag and the two-developer demonstration on each built binary. |
| `sbom` | Nothing (`contents: read`). | `cargo cyclonedx` from the tag, for each target. |
| `sbom-attestation` | `id-token: write` and `attestations: write`, to sign. | Nothing it compiles. |
| `platforms-green` | `actions: write`, only to dispatch `macos-postmerge.yml` on `main` for the release commit's first parent; `contents: read`. | `scripts/green-sha.sh` from the release commit. `publish` waits on it, so a parent not green on Linux, Windows and macOS post-merge leaves the release a draft. |
| `publish` | `contents: write`, `id-token: write` and `attestations: write`. | Upload of the built assets, signing, and publication of the draft. |
| `release-pr-fixtures` | Nothing (`contents: read`). | When the release pull request's head lacks its fixtures, `scripts/release-fixtures.sh` on that head (ADR 0058): its `--locked` build, its demonstration and its `golden_stores` test; hands on a patch. |
| `release-pr-fixtures-push` | Nothing with `GITHUB_TOKEN` (`permissions: {}`); the release GitHub App's token, with `contents: write` only. | `git apply` of that patch onto the head it was built from, refused if it touches a path other than the release's stores, frozen lists, `tests/protocol.rs` or `docs/*.md`; a push to the fixed release branch, never forced. Nothing from the checkout runs. |
| `release-fixtures` | Nothing (`contents: read`). | `scripts/release-fixtures.sh --check` at the tag, which rewrites only the frozen lists and compares them; for a tag without stores, `scripts/release-fixtures.sh` from the tag: the tag's `--locked` build, its demonstration and its `golden_stores` test; hands on a patch. |
| `release-fixtures-pr` | Nothing with `GITHUB_TOKEN` (`permissions: {}`); the release GitHub App's token, with `contents: write` and `pull-requests: write`. | `git apply` of that patch, refused if it touches a path other than the release's stores, frozen list or `docs/*.md`; a push to `release-fixtures/vX.Y.Z` and a pull request, ready for review. Nothing from the checkout runs. |
| `verify-published` | Nothing (`contents: read`, `attestations: read`). | The published install script and binary, downloaded from the release. |
| `homebrew-tap` | Nothing with `GITHUB_TOKEN` (`contents: read`, `attestations: read`); after every `verify-published` job passed, the release GitHub App's token for `Langspan/homebrew-tap` only, with `contents: write`. | `scripts/homebrew-formula.sh` from the tag, through a sparse checkout, on the release's `SHA256SUMS` once each archive matched it and passed `gh attestation verify`; then `gh api` writes `Formula/langspan.rb` on the tap's `main`. Nothing from the tap is cloned or run. |
| `npm` | Nothing with `GITHUB_TOKEN` (`contents: read`, `attestations: read`); `id-token: write`, for npm trusted publishing (OIDC) and provenance. No long-lived npm token. | The reusable `npm-publish.yml`, after every `verify-published` job passed: the tag's checkout, the archives checked against `SHA256SUMS` and their attestations, then the publish of both packages ([npm publishing](#npm-publishing)). |
| `withdraw` | `contents: write` and `issues: write`, to edit release flags and open an issue. | `gh release` and `gh issue`; no checkout. |

The daily `@latest` train (`latest-train.yml`) uses these jobs.

| Job | Writes | Runs |
| --- | --- | --- |
| `evaluate` | Nothing. `GITHUB_TOKEN` has read access to actions, contents, issues and pull requests. | Checks out `main` without persisted credentials. Reads npm dist-tags, Git history, issues and check results. Reports the release pull request number and head when the gates pass. |
| `soak` | `GITHUB_TOKEN` has `actions: write`. | Dispatches missing Nightly DST, Fuzz and Load runs on the `@next` tag, including during a dry run. Leaves release state unchanged. |
| `promote` | No permissions on `GITHUB_TOKEN`. In the `release` environment, the job mints a short-lived release GitHub App token for this repository with `contents: write` and `pull-requests: write`. | When the gates pass in live mode, enqueues the release pull request with `--match-head-commit` set to the head that `evaluate` checked. No checkout or publication. |
| `verify-latest` | Nothing (`permissions: {}`). | After a successful Release run on this repository's `main`, installs the version npm lists as `latest` into an empty home and runs `langspan --version` and `langspan demo`. Runs no code or artifacts from the triggering workflow run. |
| `kill-switch` | `GITHUB_TOKEN` has `issues: write`. | If `verify-latest` fails, opens or comments on the `@latest train paused` issue with the rollback command. Leaves npm dist-tags unchanged. |

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: an archive that did not come from this repository's workflow | A build provenance attestation over every file in `SHA256SUMS`, signed with the run's OIDC identity through Sigstore, and checked with `gh attestation verify -R Langspan/LangSpan.dev`. | A user who skips the check gets no protection. macOS archives are not Developer ID signed. |
| **Tampering**: a dependency or action changes what is built | `--locked` builds on the pinned toolchain with no cache; every action pinned by commit SHA; `cargo deny` on every pull request; release jobs build from the tag release-please created. | A compromised crate already in `Cargo.lock`, or a compromised runner image, is built and attested like any other; the attestation proves where a file was built, not that its inputs were sound. |
| **Tampering**: a release changed after publication | Assets are attached to a draft and only then published, so the release can be immutable (a repository setting). | Until immutable releases are switched on, a maintainer can replace assets; the attestations would then no longer match. |
| **Repudiation** | The provenance names the workflow, commit and run; the run log is kept by GitHub. | Log retention is GitHub's. |
| **Information disclosure**: build paths or tokens in the binary or logs | Paths remapped with `--remap-path-prefix`; checkouts do not persist credentials. Actions secrets hold two GitHub App private keys, each used only to mint short-lived installation tokens: the release app's key for this repository in `release-please` (contents, pull requests and issues write), in `release-fixtures-pr`, `release-pr-refresh` and the latest train's `promote` (contents and pull requests write), and in `release-pr-fixtures-push` (contents write), and for `Langspan/homebrew-tap` alone in `homebrew-tap` (contents write); and in `ratchet-tighten.yml`, `LANGSPAN_APP_ID` and `LANGSPAN_APP_KEY` must be created as environment secrets of the `ratchet-tighten` environment with deployment branches limited to `main` and `trunk` (repository secrets would let any writer read them from a pushed branch's workflow), used only in the `open-pr` job (`environment: ratchet-tighten`, `permissions: {}` for `GITHUB_TOKEN`) with contents and pull requests write for this repository alone. The `schedule` trigger runs the default branch's (`main`) copy of `ratchet-tighten.yml`, while `workflow_dispatch` can run any branch's copy; restricting the environment's deployment branches keeps the secrets off other branches. In `ratchet-tighten.yml`, the `tighten` job runs `trunk`'s `tools/gate-checks` and Python with `contents: read` and no secrets and uploads a patch artifact; `open-pr` mints the token only after `tighten` finishes, runs no repository code, rejects any patch containing `GIT binary patch` before applying it, verifies with `git diff --cached --no-renames --raw` that every entry is a plain-file modify (`100644` to `100644`, `M`) of a tightened `scripts/ratchets/` table or baseline or a delete (`100644` to `000000`, `D`) under `scripts/ratchets/baseline/`, pushes only `bot/ratchet-tighten` and opens or updates a pull request against `trunk`. While `LANGSPAN_APP_ID` or `LANGSPAN_APP_KEY` is absent, `open-pr` skips with a notice. No other job receives an App token, and no app OAuth client secret is used. `prune-landed-branches.yml` holds only `GITHUB_TOKEN` with `contents: write` and `pull-requests: read`, runs no repository code, and deletes a branch only when it is not `trunk`, `main`, `cla-signatures` or `dependabot/*`, `git cherry` shows every commit on `trunk`, its tip is a day old, no open pull request has it as head or base, its tip has not moved and it holds no merge commit `trunk` lacks; it deletes at most 25 a run and logs `DELETED <branch> <tip sha>`. | A branch deleted in error by `prune-landed-branches.yml` is restored by pushing the logged sha back. Anyone who can change `release.yml` or `latest-train.yml` on `main` can use the release app's key. For `ratchet-tighten.yml`, `schedule` runs `main`'s copy and `workflow_dispatch` can run any branch's copy; with `LANGSPAN_APP_ID` and `LANGSPAN_APP_KEY` scoped as environment secrets of `ratchet-tighten` restricted to `main` and `trunk`, anyone who can change `ratchet-tighten.yml` on `main` or `trunk` (both require reviewed merges) or loosen that environment's deployment-branch rule can use `LANGSPAN_APP_KEY`, whereas creating them as repository secrets would let any writer read them from a pushed branch's workflow. A leaked release key mints tokens until revoked in the app's settings, including for the tap, whose formula every `brew upgrade` installs from; a formula is Ruby that Homebrew runs as the user. A leaked `LANGSPAN_APP_KEY` can push branches and open pull requests in this repository until revoked. |
| **Elevation of privilege**: a pull request or a dependency gains write access | `permissions: {}` at the top of each workflow; each job names its own. Release jobs never run on `pull_request`. Signing permissions are only in jobs that compile nothing. | Merging the release pull request starts publication whether the owner or the train merges it. |
| **Tampering**: `verify-published` runs a downloaded installer and binary | Before running anything, the job checks the archive and `install.sh` against `SHA256SUMS` and runs `gh attestation verify` on the archive for this repository's `release.yml`, with and without the attached bundle and for the SBOM. The install runs with `HOME` in the runner's temporary folder, and its token is read-only (`contents: read`, `attestations: read`). It takes only the demonstration script from the tag, through a sparse checkout without persisted credentials. | `install.sh` is checked only against `SHA256SUMS` from the same release, so a replaced release could run its own script; on a hosted runner that script holds only the read-only token, and the job's failure then triggers `withdraw`. |
| **Tampering**: the Homebrew formula installs other bytes | `homebrew-tap` runs only after every `verify-published` job passed, and writes only this release's four archive URLs with the checksums from a `SHA256SUMS` that each downloaded archive matched and whose archives passed `gh attestation verify`. `scripts/homebrew-formula.sh` accepts only a `vX.Y.Z` tag and writes nothing when an archive's checksum is missing or malformed. Homebrew checks each download against the formula's SHA-256. | Anyone with write access to the tap can change the formula; Homebrew doesn't check attestations, so a user who wants that check runs `gh attestation verify` on the archive. |
| **Elevation of privilege**: `withdraw` edits releases and opens issues | It runs only when `verify-published` failed, checks out nothing and runs only `gh` with a token scoped to `contents: write` and `issues: write`. The tag comes from the release-please job's output and reaches the shell through `env`, not through expression interpolation; the issue body holds only the tag, the run URL and fixed text. | The token could edit any release or issue in this repository for the job's 5 minutes; only the fixed `gh` commands in `release.yml` hold it. |
| **Denial of service**: a false verification failure withdraws a good release | `withdraw` changes only the prerelease and latest flags; it deletes no asset or tag, and the issue links the run. | Until a maintainer restores the flags by hand ([Withdraw a release](../development-process.md#withdraw-a-release)), `releases/latest` points to the previous release. |

## The install script

[`scripts/install.sh`](../../scripts/install.sh), attached to each release,
is the quickstart's one-line install. Piped to `sh`, it runs as the user and
trusts what the release serves: it downloads `SHA256SUMS` and one archive,
checks the archive's SHA-256, runs `gh attestation verify` on it when the
GitHub CLI is installed and signed in, extracts one file and replaces
`~/.local/bin/langspan`. The script itself is checked only by HTTPS; the
user who wants more downloads it first and runs
`gh attestation verify install.sh -R Langspan/LangSpan.dev`.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: a server other than GitHub answers | Every download uses `curl --proto '=https' --tlsv1.2`, so a redirect to plain HTTP is refused; the URLs are fixed to this repository's releases. A test runs the script against a stand-in `curl` that refuses any call without `--proto =https`. | Whoever controls the release, or a certificate authority the system trusts, can serve any file. |
| **Tampering**: an altered archive | The archive's SHA-256 must match its line in `SHA256SUMS` before it is extracted; a mismatch installs nothing. | `SHA256SUMS` comes from the same release as the archive, so the checksum catches a broken or partial download, not a replaced release. With gh installed and its active github.com account signed in, the script also runs `gh attestation verify` on the archive for this repository's `release.yml` before extracting it; a failure installs nothing and shows the first 2000 bytes of gh's output. The sign-in check, `gh auth status --active --hostname github.com`, looks at that account only: a bare `gh auth status` fails when any other account or host has a sign-in problem, which would skip the attestation. A test runs it against a stand-in `gh` that verifies, rejects, is signed out, or has another account's sign-in expired, and with no `gh` on PATH. | Without gh, signed out of github.com, or with gh older than 2.49, provenance isn't checked; the script prints that it was skipped. gh is found on PATH, so a same-user process can replace it. Each `gh` call is stopped after 30 seconds (the sign-in check) or 120 (the attestation). |
| **Tampering**: a crafted `SHA256SUMS` or archive writes outside the temporary folder | Exactly one listed name must match `langspan-v*-TARGET.tar.gz` with only `[0-9A-Za-z._-]`; only `NAME/langspan` is extracted, into a fresh `mktemp -d` folder removed on exit; the extracted file must be a regular file, not a symlink. Downloads are capped at 64 KiB and 256 MiB. A version argument must look like `v1.2.3`. The script opens the verified, installed binary by its absolute path only in a foreground terminal. It never runs commands from the manifest or executes the unpacked copy. | `tar` itself parses the archive. |
| **Tampering**: a failed install breaks the old binary | The new binary is copied next to the destination, made `0755`, then moved over it with a rename, so a running `langspan` is not overwritten in place and a failed copy leaves the old one. | A same-user process can change `~/.local/bin` meanwhile; same-user races are not an isolation boundary. |
| **Spoofing**: an older `langspan` runs instead of the new one | After the install, the script finds the `langspan` the shell would run first on PATH, compares its folder with `~/.local/bin` after resolving symlinks, and when they differ names that file and prints the line that puts `~/.local/bin` first. It changes no shell startup file. | The user must run the printed line; a shell that has already looked up `langspan` may need `hash -r`. |
| **Information disclosure** | The script sends only the download requests, and when gh is present, gh's own requests to GitHub for the sign-in check and the attestation. gh uses its own sign-in, which the script never reads. It sends no telemetry. | GitHub sees the requests, as for any download, and with gh signed in, which account looked up the attestation. |
| **Elevation of privilege** | The installer writes to `~/.local/bin` and a temporary folder without root. The guide reads from the controlling terminal, previews its changes and asks for approval. `LANGSPAN_NO_SETUP=1`, CI, background jobs and redirected output skip the guide. | Anyone who can write `~/.local/bin` can already replace the binary. |

## The npm package

[`packaging/npm`](../../packaging/npm) (issue #85) is a launcher and an
install step with no dependencies. A maintainer stages it from a release's
`SHA256SUMS` with `stage.js` after checking the archives with
`gh attestation verify`, which writes the package's version and its four
archive digests into the staged copy; the checkout's copy is `private`, so
npm refuses to publish it unstaged. When npm installs the package, its
`postinstall` step (`install.js`) downloads one archive from that version's
release and puts the binary in the package's own `vendor` folder; the
launcher (`bin/langspan.js`) runs it. The `npm publish` workflow stages and
publishes it for a release ([npm publishing](#npm-publishing)).

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Tampering**: an altered archive | The digest comes from the package, not from the release: the archive's SHA-256 must equal the one staged into the package before anything is extracted, so a release asset replaced after staging installs nothing. `stage.js` takes a `SHA256SUMS` only when it lists exactly one archive per target, all of one version. A test serves altered archives from a local HTTP server and checks that nothing is installed. | Whoever can publish the npm package can pin any digest; the registry's integrity hash and the account's controls are the boundary there. The digest is only as good as the maintainer's attestation check before staging. |
| **Tampering**: a crafted archive writes outside the package | Only `NAME/langspan` is extracted, into a fresh temporary folder inside `vendor`, which is removed afterwards; the result must be a regular file, not a symlink, and is moved into place with a rename, so a failed install leaves no partial binary. An archive name in `SHA256SUMS` can hold no path separator. | `tar` itself parses the archive. |
| **Spoofing**: the launcher runs something else | The launcher runs only `vendor/langspan` beside it, with the arguments as given and no shell. | A same-user process can replace the file, as it can any installed binary. |
| **Information disclosure** | The install step sends one GET request for the archive and nothing else: no telemetry, no other call. A test records every request the local server receives. It runs no `langspan` command and writes nothing outside the package's folder, so it changes no host configuration. | GitHub sees the download, and the registry sees the package install. |
| **Denial of service** | The download is capped at 256 MiB and 10 minutes, and `tar` at 60 seconds, the bounds of the install script. A failed download, an oversize one or a refused connection fails the install with a message that says what to do. | None known. |
| **Elevation of privilege** | The install step runs as whoever runs npm, with no root of its own, and doesn't run `langspan setup`. A platform outside the four targets downloads nothing. | npm runs install scripts with the installing user's rights; `--ignore-scripts` skips it, and then the launcher says how to run it. |

## npm publishing

`.github/workflows/npm-publish.yml` publishes `langspan` and
`@langspan/client` for one published release. The release workflow calls it
once the published archives pass verification, and it also runs when a person
publishes a release or dispatches it with a tag. It checks out the tag, checks
each archive against `SHA256SUMS` and its attestation from the release
workflow, runs both packages' tests against the release's Linux binary, stages
the CLI package, fails unless both packages' versions equal the tag's, and
publishes both with npm provenance. It publishes through npm trusted
publishing (issue #826): npm 11.5.1, installed in the job, exchanges the job's
GitHub OIDC token for a short-lived credential, and no long-lived npm token is
stored or passed. Both packages trust `release.yml` in this repository, bound
to the `npm-release` environment below once the owner sets it, so only the
release workflow's call can publish. A dispatch
or release-event run of `npm-publish.yml` is not a trusted caller and npm
refuses its publish; for those to publish, the owner adds `npm-publish.yml`
as a trusted publisher of both packages on npmjs.com first.

The `publish` job of `npm-publish.yml` runs in the `npm-release`
environment. Its deployment branch policy is "Selected branches and tags"
with the branch `main` alone and no tag rule: `release.yml` runs on `main`,
so its call deploys, and a run on any other branch or tag does not. A
release event runs on its tag, so it is refused; a republish is dispatched
on `main` with the tag as input, since the job checks out that tag itself.
The release event of a pre-release, such as each `@next`, skips the job.
npm's trusted publisher for `release.yml` is bound to `npm-release`, and so
is one for `npm-publish.yml` if the owner adds it.

`.github/workflows/next.yml` publishes `langspan` alone, as an automatic
`@next` pre-release of `main` under npm's `next` tag (issue #1409). Its
`publish` job holds `id-token: write` and no repository permission, runs in the
`next` environment and runs only in a run of `main`'s copy: a schedule or
`workflow_run` starts `main`'s copy, which cuts in place, and a run on any
other ref may only be a dry run. npm allows up to
10 trusted publishers per package and checks the calling workflow's file
name. The owner sets up:

1. the `next` environment with a custom deployment branch policy of the
   branch `main` alone, not `trunk` and not `*`; required reviewers are
   optional;
2. the `next-policy-review` environment with the owner as required reviewer
   and self-review prevented, which a run with `policy_reviewed_through`
   waits on before it publishes;
3. `next.yml` as a trusted publisher of `langspan` on npmjs.com, bound to the
   environment `next`;
4. the `npm-release` environment with the policy above;
5. the trusted publisher of both packages for `release.yml`, and one for
   `npm-publish.yml` if it is added, bound to `npm-release`;
6. a check that release-please ignores the `vX.Y.Z-next.*` tags when it
   works out the next release;
7. `RELEASE_APP_ID` and `RELEASE_APP_PRIVATE_KEY` as secrets of the `next`
   environment and of the `release` environment, both limited to `main`, with
   no repository copy (#1456), so no other branch's workflow can read the key.

The `release tags` ruleset lets only the release app create, move or delete
a tag `v*`, so `publish` creates the pre-release and its tag
`vX.Y.Z-next.*` with a token of that app, for this repository's contents
alone, and the workflow's own token can't. `evaluate` maps npm's `next`
version to its commit through that tag, so the tag stays under the ruleset. `publish` reads the two secrets inside the `next` environment, and
the jobs that mint the app's token in `release.yml` and `latest-train.yml`
read them inside the `release` environment (#1456). Both environments admit only a run of
`main`, and admins can't bypass that. As repository secrets, any workflow
run on any branch that a writer pushes could read the app's key and mint a
token that creates or moves a `v*` tag, so no repository copy exists: only
a job that enters one of the two environments reads them.
`tests/ci_workflows.rs` refuses a job that reads `secrets.RELEASE_APP_*`
outside them.

`next.yml`'s `evaluate` job refuses a run that would publish while `next`
has any other branch policy, and a `policy_reviewed_through` run while
`next-policy-review` has no required reviewers. Anyone with write access can
dispatch a modified copy of `next.yml` or `npm-publish.yml` from their own
branch; only npm's binding to the environment and that environment's branch
policy stop the copy from publishing. A writer who can push to `main` can
change those workflows there. A landing passes Tier 1, not the merge queue,
so the owner's review of
[hosted policy](#hosted-policy-the-changes-that-wait-for-the-owner) gates them:
`next.yml`, `release.yml`, `npm-publish.yml` and `release-build.yml` are
listed, and so is each file they run except those that section names with
the reason.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: a package published from elsewhere | npm accepts a publish only through OIDC from `release.yml` in this repository in the `npm-release` environment, and, once the owner adds it, from `next.yml` in the `next` environment for `@next` pre-releases. Each version carries npm provenance naming this repository, the workflow and the tag's commit. The workflow runs only in this repository, and only for a tag that names a published release that isn't a prerelease. | Until the owner deletes the `NPM_TOKEN` repository secret and sets each package to disallow tokens, an old token could still publish without provenance. |
| **Tampering**: altered packages | The CLI package pins only digests that matched both `SHA256SUMS` and the release workflow's attestation. Both packages' tests pass before either is published, and both publishes come after the version check. | `npm ci` and the client's build run code from `typescript` in the job that holds `id-token: write`, checked only against the lockfile's integrity hashes; such code could request an OIDC token and publish. |
| **Repudiation** | The run log, the provenance statement and the registry's publish record name the run and commit. | None beyond GitHub's and npm's records. |
| **Information disclosure**: a credential leaks | No npm token is in either workflow. The OIDC credential is short-lived and minted per publish; the checkout keeps no Git credential. | A compromised step could use the credential during the job. |
| **Denial of service** | A rerun skips a version npm already has, so a partial publish can be finished. The job stops after 30 minutes. | A changed workflow file name or repository breaks the trust until the owner updates it on npmjs.com. |
| **Elevation of privilege** | `contents: read`, `attestations: read` and `id-token: write`, the last only for trusted publishing and provenance. | None beyond the job's own steps. |

## The Claude Code plugin

[`packaging/claude-code-plugin`](../../packaging/claude-code-plugin) (issue #85)
holds only a manifest and hook entries, no code and no binary. Claude Code
copies it from this repository when a person runs `/plugin install`, and then
runs its hook commands and its MCP server as that person, as it runs the
entries `langspan setup` writes. `tests/claude_plugin.rs` holds its hooks equal
to the user-level install's.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: another `langspan` runs | The commands are the user-level install's, run with the shell's `PATH`. | `setup` writes the binary's absolute path; the plugin can't know it, so an earlier `PATH` entry the user can write wins. Such a process already runs as the user. |
| **Tampering**: altered plugin files | Claude Code fetches the plugin from this repository's marketplace file; branch protection and review guard both. The hook commands take no input from the plugin beyond their fixed words. | Whoever can push to the default branch can change what the hooks run, as they can change the binary. |
| **Information disclosure** | The plugin adds no network call and no file outside what the hooks and `langspan mcp` already read. | None beyond the hooks' own. |
| **Denial of service** | The same host timeouts as the install: 5 seconds, and the between-step watcher's 21 minutes. With both the plugin and `setup`, each hook runs twice. | The install guide says to use one or the other; `doctor` doesn't detect both yet. |
| **Elevation of privilege** | Runs as the person who installed it, with the rights `setup`'s hooks have. Nothing runs at install time. | None known. |

## The person-touches report

`langspan report touches` ([`src/cli/touches.rs`](../../src/cli/touches.rs))
runs only when a person asks for it, never from a hook, the coordinator or CI.
It reads a repository's merged pull requests and `needs-owner` issues through
`gh pr list` and `gh issue list`, or a file it saved earlier.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Tampering**: review or comment text steers the report | Bodies are searched only for one fixed marker line; nothing in them is parsed, run or printed. The report prints numbers, dates and the logins passed with `--person`. | Anyone who can comment can add the marker to hide a touch, or leave it out of an agent's comment to add one. |
| **Tampering**: an altered or malformed saved file | `--from` reads at most 64 MiB, refuses a file whose `version` differs and exits 1 on one of the wrong shape; its counts are only as true as the file. | A hand-edited file gives a different report. |
| **Information disclosure** | gh's GET requests use gh's own sign-in, which `langspan` never reads. The saved file holds logins and numbers, no text or email address. | GitHub sees the requests. |
| **Denial of service** | At most 1,000 pull requests and 1,000 issues per read, and each `gh` call times out after 300 seconds. | None known. |

## CI build cache

The Rust checks (`check.yml`) restore two build caches, each in its own `actions/cache` entry: the Cargo build cache (the crates registry, compiled dependencies in `target/` and the cargo-nextest binary) and the `cargo-audit` binary. There is no compiler cache (sccache was removed). What a job restores is code it then runs, so each cache is a boundary between runs. The `cargo-nextest` binary is never trusted from cache: `scripts/install-ci-tools.sh` downloads its upstream release every run and verifies it against a pinned SHA-256 before unpacking. `bench.yml`, which runs the benchmark dry runs, restores `check.yml`'s Cargo build cache entry for its platform the same way and saves nothing, as `dst-nightly.yml` does for the Linux entry. The threat to rule out is a pull request or merge group writing an entry that a later run on `trunk`, `main`, or a release restores. The release workflow uses no cache.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Tampering** (cache poisoning): a pull request plants compiled code that `trunk` or `main` runs | Only a `push` run on `refs/heads/main` or `refs/heads/trunk` saves (`actions/cache/save`, after its checks pass or fail, never after a canceled or timed-out run; the Cargo build cache also never after a run that built no tests (`scripts/ci-cache-prune.sh`)); pull requests, merge groups, nightly runs and manual runs only restore, and `cold` manual runs restore nothing. A failed check doesn't change who wrote the entry: it holds what the trusted branch's own committed code built, as a passing run's does. GitHub also scopes an entry to the branch that saved it, so `main` cannot restore entries saved by `trunk` or a pull request, and `trunk` cannot restore entries saved by a pull request. Every action is pinned by commit. | Code pushed to `trunk` or merged to `main` runs with the job's token and saves what it builds; `main` requires a reviewed merge through the merge queue, and `trunk` requires push access to the repository. A compromised runner image or cache service is outside this control. |
| **Tampering**: a release built from cached artifacts | `release.yml` restores no cache and builds with `--locked` from the tag (see the release pipeline). | None known. |
| **Spoofing**: a stale entry taken for a current one | The Cargo build cache key names the runner's OS and architecture, the job, the toolchain and the lockfile; cargo's fingerprints rebuild anything whose inputs differ. Every run falls back by prefix to the latest trusted entry for the same platform, job and toolchain (`rust-v1-…-`, `cargo-audit-v1-…-`); the fallback is still a trusted branch entry, so the boundary doesn't move. | A run can restore an entry from an older commit or lockfile; cargo rebuilds what changed. An entry saved after a fallback can keep older compiled artifacts; the size limit bounds disk use, and bumping `v1` in a key drops older entries. |
| **Repudiation** | The run log names each key restored and saved. | Log retention is GitHub's. |
| **Information disclosure**: a secret in a cached path | The paths hold build outputs, the public crates registry and public tools; no step that writes them receives a secret, and checkouts don't persist credentials. | Anyone who can read the repository's Actions caches can read the entries, which hold only what a public build produces. |
| **Denial of service**: an entry that grows until it evicts the others | Trusted pushes prune the workspace's own crates, the release build and test reports from `target/`, then save the Cargo cache only when the total is at most `CACHE_LIMIT_MB` (2,048 MB), warning otherwise (`scripts/ci-cache-size.sh`). An entry is saved once per key. | A cold cache slows a run: it builds every dependency, which the job timeouts allow. |
| **Elevation of privilege** | The cache needs no token permission beyond `contents: read`. The flaky test, nightly and `main-red` reports, the only other writers in `check.yml`, hold `issues: write` and no other scope, except that `main-red` also holds `actions: write` to start `rerun-failed.yml`. That workflow checks out nothing and runs no repository code: with `actions: write` alone, it takes a run id (refused unless all digits, and passed through the environment), refuses any run but a `check.yml` push run on `main`, waits at most 30 minutes for it to end and reruns its failed jobs only on the first attempt of a failed run, so one rerun at most. The flaky test and nightly reports check out nothing and run no repository code; so does `bench.yml`'s nightly report, its only writer, with `issues: write` alone. `main-red` checks out the pushed commit of `main` (or, for a manual dry run, which writes nothing, the branch it was started on) without keeping credentials and runs `gate-checks ci-main-red`, built from that checkout, which reads the run's jobs, logs and JUnit reports and the commits since the last green run as public data. Every child call has a timeout and is read as it runs, never past a cap: a log to its first 32 MiB, other output to 16 MiB (more fails the call), errors to 64 KiB. At a cap or the timeout the call is stopped. | Log lines, test names and commit subjects are repository and job output: they reach the issue capped (15 log lines of 300 characters, 50 tests, 50 commits) in a fenced block or inline code, so no mention or markup in them takes effect. The command is code from `main`, which only the merge queue changes. |

The full lane's test shards run code another job built: the build job
uploads its nextest archive and the cargo-nextest that made it as an
artifact of the same run (`tests-linux`, `tests-macos`, kept one day), and
each shard runs them. That artifact is no wider a boundary than the build
itself. Only jobs of the same run can write it, every one of them runs the
commit under test with `contents: read`, and shards never run on a pull
request, so a fork's code never reaches one. A shard restores and saves no
build cache. The `Linux` and `macOS` checks read only the shards' JUnit
reports, bounded at 64 MiB each by the scripts that parse them, and fail
unless the build and every shard passed. A canceled or timed-out part
fails them; it doesn't leave them skipped.

The Linux benchmark dry runs run on the owner's self-hosted runner, which
keeps its disk between jobs
([`tests/ci_workflows.rs`](../../tests/ci_workflows.rs)); no
`check.yml` job does, so no required check runs there. The threat is a
fork's code leaving something on the machine that a later run on `main`
executes. The job picks the runner only for an event other than
`pull_request`, or for a pull request whose branch is in this repository.
A fork's pull request gets `ubuntu-24.04`, and `tests/ci_workflows.rs`
holds that rule. The residual risk is that someone who can push a branch to
this repository can leave state on the machine, and that state could change
the result of a later run there. They can already open a pull request whose
code CI runs. The job saves no build cache and publishes no release, so
the most such state can change is the result of a check that isn't
required.

The fuzz workflow (`fuzz.yml`) restores and saves no cache, and runs only
nightly on `main` or when started by hand, never for a pull request. Its fuzz
job has only `contents: read` and keeps no credentials; a crashing input
leaves the run only as an artifact of that run. Its one writer,
`nightly-report`, runs only for a scheduled run on `main`, holds `issues:
write` and no other scope, checks out nothing and runs no repository code;
the issue text is the commit, the run's link and the artifact's link, never
fuzz output.

## The CLA check

`cla.yml` asks each pull request's authors to sign [CLA.md](../../CLA.md)
by comment (issue #539). It runs on `pull_request_target` and
`issue_comment`, so a fork's pull request gets a token that can write:
`contents: write`, to push signatures to the `cla-signatures` branch, and
`statuses: write`, to set the `CLA` status. The boundary is fork-controlled
data (commit metadata and comments) reaching a job that holds that token.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Elevation of privilege**: a fork's code runs with the writing token | The job checks out the base branch, never the pull request's head, keeps no checkout credentials, and builds and runs only `gate-checks cla` (`tools/gate-checks`, through `scripts/gate-checks.sh`) from that checkout, building before any step holds the token. The pull request, its commits and comments arrive through `gh api` as JSON files; no field reaches a shell command or the command's source. `tests/cla.rs` holds that the workflow names no other ref. | The token can push any branch except protected ones; only code from the base branch holds it. |
| **Spoofing**: a commit names a maintainer or a bot as its author | A commit's author is an email anyone can set, so the pull request's opener, whom GitHub authenticated, must also be signed or exempt. A signature counts only from a comment by the opener or a commit's author, and is stored by account id. Exemption for bots uses GitHub's `type: Bot`, not the login; for maintainers, the opener's `author_association` (`OWNER` or `MEMBER`), which GitHub sets, or a login in the repository variable `CLA_EXEMPT`, which only an administrator can change. A commit whose email has no account fails unless such a maintainer opened the pull request, and so answers for it. | A commit naming a login in `CLA_EXEMPT` passes as that maintainer's, so its opener must still be signed or exempt. Someone can open a pull request carrying another person's commits under their own signature; they then answer for those commits under the CLA, as the opener does under Apache-2.0 section 5. |
| **Tampering**: a forged or altered signature record | Only the workflow pushes the branch; it writes the commenter's id and login from the API, never comment text. A ruleset can restrict the branch to the workflow's token. | Anyone with write access to the repository can edit the branch; its history shows who did. |
| **Repudiation** | Each signature keeps the comment's URL and time and the CLA version, and is a commit on the branch. | A deleted comment leaves the record and its URL. |
| **Denial of service**: a flood of comments or an oversized pull request | Only a comment holding the sign line starts the job; one run per pull request at a time; inputs are capped at 64 MiB, each Git call times out after 60 seconds, a refused push is retried at most 5 times, and the job stops after 15 minutes, which leaves room to install the toolchain and build `gate-checks`. Commits are listed through `compare`, which pages past the 250 that a pull request's own commits endpoint stops at; a list shorter than the pull request's count fails without a status. | A required `CLA` check then blocks until a run reads every commit. |
| **Spoofing**: someone claims the repository admin exemption | The workflow asks GitHub for the authenticated pull request opener's collaborator permission only when the head and base are in the same repository. The check requires an admin role for the opener's numeric account ID. An unavailable lookup grants no exemption. Identified contributors still need a signature or an existing exemption. | GitHub controls the account and permission metadata. |
| **Information disclosure** | The record holds public GitHub logins and ids, comment URLs and times, no email. | None known. |

## Mixed versions and `doctor`'s version check

Roadmap I5 ([ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md#i5-mixed-versions-as-built))
adds no download and no binary replacement: LangSpan never fetches,
verifies or installs a release itself. It widens two existing boundaries.
`doctor` reads the executable named in a host's hook or MCP configuration,
which a repository can supply. The socket also answers one more read-only
request, `version`.

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Elevation of privilege**: a repository's settings name a program that `doctor` would run | `doctor` reads the file for its version marker and never executes it, nor any program a configuration names. | None from `doctor`; the host still runs whatever its hooks name, as before. |
| **Spoofing**: a planted file carries a false version marker | The marker only changes a `doctor` line. Exactly one well-formed marker is accepted; two different ones read as no version. | A crafted file can make `doctor` report a matching version. It cannot change what runs. |
| **Denial of service**: a huge or endless file named as the executable | At most 1 GiB is read, in 1 MiB pieces, with a bounded marker length; a file that cannot be read is reported, not retried. | Reading a large file takes as long as the disk needs; `doctor` is run by the person, not on a hot path. |
| **Information disclosure**: the `version` answer | It holds the build version and the daemon's process ID, on the owner-only socket. | None beyond what `ps` shows the same user. |
| **Tampering / repudiation** | `version` is never recorded and changes no state. | None. |

## Failure cases guarded by tests

Whole-set admission cannot partially hold free files after a conflict. A missing
reply cannot make an identical retry obtain a new grant. Reusing an ID for a
different command or semantic tool input is rejected. Restart advances generation
and invalidates old authority. Expired, invalidated and mismatched observations
cannot revive or complete leases. Another current lease from the same session
must remain visible as a concurrent holder.

A transaction failure must leave event history and published state unchanged.
A scan failure must not publish a partial snapshot, and a file-kind change must
remain visible even with the same content digest. Clean snapshot paths must pass
the same path grammar as later disk events. Process observations may not release,
renew or grant admissions. Verified workspace metadata must not be supplied over
the wire, and nested registration may not duplicate an active physical claim.
Installer regressions cover stable ownership and refusal to replace symlinks.
A message reaches each recipient once and never its sender, a look from outside
acknowledges nothing, a handoff goes to exactly one other session, and a
message whose rendered line could not fit is not selected for that briefing.

A panic on any coordinator thread ends the process with status 1 after one
`daemon_stopping` line with reason `panic`, and removes its socket first, so
the login service restarts it and a hook may start one; the process never keeps
accepting requests it cannot answer. A hook keeps its own panic fallback.
`doctor` names a coordinator that accepts connections but does not answer, and
says how to restart it. Its connection probe is nonblocking with a 1-second
deadline, so a full listen backlog reports the coordinator as unreachable
instead of stalling `doctor`.

These tests establish specific component properties. Full current socket CI and
real native-host M3 acceptance remain separate checks in
[implementation status](../IMPLEMENTATION_STATUS.md).

## Deliberately uncovered guarantees

A path can be replaced after checking. Hard links are rejected when observed,
but filesystem races, mount aliases, independent coordinators, external editors
and delayed native tool actions can bypass admission. Cooperative leases do not
provide filesystem fencing.

The semantic input digest does not validate the source version previously read
by an agent. Once an earlier holder finishes, a stale whole-file replacement can
be admitted. Nor do queryable intents and changes prove the receiving model saw
them before choosing an edit. Source-base validation and verified context
delivery need their own host contracts and acceptance evidence.

`lease_valid` is a point-in-time result. An old `admitted` payload alone is not
current authority. Retry the same request ID to recover the original outcome;
use a new ID for a new operation. A transport error remains unknown/unavailable.
`status` answers within one frame however long the history: it lists open
admissions and live or recent sessions, counts closed admissions per session,
and names anything else it left out to fit. `status --all` pages through every
record after an opaque cursor, each page within the same byte budget as event
reads; a cursor the coordinator did not give is refused, never guessed at,
including a position at the integer limit. Records read across pages are each
as they were when their page was answered. A record larger than a page is sent
in parts that the reader joins, up to 8 MiB, and resumes inside a record only
if its JSON is unchanged; otherwise it starts that record again. Decisions that
need a part the bounded view may leave out (landing retries, doctor, automatic
checks) read it complete instead of treating it as absent.
Coverage aggregation is unfinished; retention is built (below). macOS path,
transport, sleep/resume and signing behavior, and Windows transport, need their
own validation. Remote publication requires a separate concrete owner-approved
data flow and threat-model update.

## Usage from a host transcript (issues #62 and #92)

With `--usage on` in its installed command (off by default; `install`,
`hooks install claude-code` and `setup` write it), the Claude Code hook reads
the session's transcript at each `Stop` and `StopFailure`, and a subagent's
own transcript at `SubagentStop`. The transcript holds the owner's prompts,
the model's output and tool results. The path is the `transcript_path` or
`agent_transcript_path` of the host's own hook event. Off, no transcript is
opened (a test puts a pipe in its place and watches for an open). Other hosts'
hooks never open one. The counts travel to the coordinator as `record_usage`
and are stored as the `usage_recorded` event; nothing reaches an agent, a
briefing, a peer or the network.

| Threat | Treatment |
| --- | --- |
| Spoofing | A same-user process can write a transcript, or a hook event naming another file, and change the counts; they are the owner's own figures, not evidence for anyone else. The session is the hook event's own, as for every other hook request. |
| Tampering (prompt injection) | Message text is never kept, so it cannot reach a briefing. The model name is kept only if it is 1 to 100 ASCII letters, digits or `.-_:/@[]`; the coordinator refuses any other. Counts are numbers. |
| Information disclosure | Lines are parsed past and dropped, one line at a time; the event holds the session, workspace, a model name, four counts and when it was recorded. A test plants marker text in the transcript and searches the event log, every file in the state directory and the hook's log line for it. The offset file `usage/SESSION` (`0700` directory, `0600` file) holds the transcript's device, inode and byte offset, never its path. An unreadable file's log line names the path, as other file errors do. |
| Denial of service | At most 4 MiB per stop, ending at the last complete line, so a long transcript is read over later stops; a line still being written waits for the next. A line over the bound is skipped and counted unread, so the reader always moves forward. The open does not wait, and anything but a regular file is refused, so a pipe in the transcript's place cannot stall the hook. A path that is not an absolute `.jsonl` file is refused unread. Two hooks of one session do not read at once: the second finds the offset file locked and records nothing. |
| Repudiation | A recorded turn is one event in the hash-chained log, keyed by the session and the byte range read, so a retried request is answered from its receipt and not counted twice. A failure records nothing and says why in the hook's log line; the stop's answer is the same either way. |
| Elevation of privilege | Read-only: the transcript is opened for reading, symbolic links are followed only as the host's own path does, and nothing is run. The hook writes only its offset file in the state directory. |

A transcript replaced by another file (another inode) is read from its start.
A resumed session whose host copies earlier messages into a new file counts
them again, since message IDs are not kept across stops.

`langspan usage` reads the recorded counts from the coordinator and, when it
exists, `prices.json` in the state directory: opened without following a
link, owner-only, at most 64 KiB, a currency of three capital letters and
at most 200 models with finite, non-negative prices; anything else is an
error naming the file and saying to fix or remove it. No price is shipped or
fetched, and a cost is printed only with that file, labeled as computed from
it.
