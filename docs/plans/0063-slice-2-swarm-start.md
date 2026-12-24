# Plan: ADR 0063 slice 2, starting a swarm in tmux panes (Claude Code only)

Refs #1142 and #1146. This is the implementation plan for slice 2 of [ADR 0063](../adr/0063-start-a-crew-from-langspan.md). See [Start a swarm](../usage/start-a-swarm.md) for current behavior.

## 0. What is in and out of scope

**In slice 2:**
- The start screen.
- `langspan swarm start --lead HOST [--with HOST,...]`.
- Registration and the brief (ADR items 5 and 6).
- The control pane, with the waiting-pane flag, the jump key and the window title (item 10, except pause).
- The task ledger (item 9).
- `tmux` as the pane engine (item 4).
- macOS, Linux and WSL only, with a refusal on native Windows (item 19).
- Harness, agent, swarm and lead used consistently in words (item 21).
- Claude Code only (item 3, limited by item 18).
- Mode is always "Your settings": no bypass flag is passed.

**Deferred:**
- Slice 3: the lead adding panes, closing a pane removing its session, detach and reattach UI, and the end of a run with panes kept for review.
- Slice 4: Codex, `cursor-agent` and `agy`.
- Slice 5: how far a run goes, the protected-check rule, autonomy modes including bypass, limits, pause and the report.
- Slice 6: Ember.

The start screen shows "How far: until checks pass" and "Mode: Your settings" as fixed, read-only lines, so slice 5 adds choices without a layout change.

**Boundary decision 1 (owner question c).** Slice 2 includes `langspan swarm stop` and a Stop key, limited to stopping the swarm's own panes.
- Without them, an experimental feature leaves unbounded processes behind.
- The engineering rule "nothing waits without a bound" points the same way.
- Slice 3 still owns the full end of a run.

**Boundary decision 2.** Starting a second swarm in a workspace where one is live is refused. The refusal names `langspan swarm stop`; reattach waits for slice 3. Closing the outer terminal leaves the private `tmux` server running, which is `tmux`'s normal behavior, and the refusal message says so.

## 1. Each requirement mapped to modules

The layers follow [the architecture module map](../architecture.md#module-map) and `scripts/ratchets/namespaces.tsv`.

| Requirement | Pure core (`langspan-core`) | Adapter or application | Interface |
| --- | --- | --- | --- |
| A swarm and its members, the lead, the cap of 4 | new `crates/langspan-core/src/swarm.rs`: `Swarm{swarm_id, workspace_id, members, started_at_ms}`, `Member{name, host, session_id, lead, state: Reserved/Started{pane, pid}/Joined/Exited}`; `MAX_SWARM = 4` | `src/swarm.rs` (application; the launcher) | `src/cli/swarm.rs` (`cli`) |
| Registration before the first turn | `decide_swarm_start` reserves each member's `claude-code.<uuid>`; `decide_swarm_attach` checks that the session and workspace match the reservation | hook: `src/hook/lifecycle.rs` calls `attach_swarm` next to `attach_wake` | – |
| The brief | `Briefing.swarm: Option<SwarmBrief>` (members with names and session IDs, the lead, whether this member is the lead, the cap). It is a response field only. | `src/briefing/render.rs` renders the fixed text; it already owns briefing text | – |
| Waiting on the owner | `ObserveSessionWaiting{session_id, waiting: Option<WaitKind>}`, with `WaitKind` = `Permission`, `Question`, `Idle` or `NotJoined`. It records an event only when the value changes, like `decide_observe_session_liveness`. | `src/hook/claude_code.rs` parses `Notification`; `src/hook/swarm.rs` (new) maps hook events to waiting changes | the control pane |
| Task ledger | new `crates/langspan-core/src/ledger.rs`: a state machine, `TaskAdd`/`TaskUpdate`/`TaskList`, events `TaskAdded`/`TaskChanged` | daemon routing only, which is generic | `langspan task …` in `src/cli/task.rs` |
| The lead's task recorded | `SwarmTaskGiven{swarm_id, at_ms, summary: Option<String>}` on the lead's first `UserPromptSubmit`. The text is kept only when `share_prompt` is on, following the same rule as `record_prompt`. | hook prompt path | – |
| Run view data | `Dashboard.swarms: Vec<SwarmView>`, a response field | `src/dashboard/terminal.rs` maps it into `Live.swarm` | `src/cli/live/swarm.rs` (new section and draw code) |
| `tmux` engine | – | new `src/tmux.rs` (infrastructure namespace `tmux`, `allow tmux process`) | – |
| Start screen and its remembered choice | – | `src/swarm.rs` stores the choice in `<state>/swarm/choice.json` (`0600`) | `src/cli/live/start.rs` (new) |
| `tmux` install command at setup | pure `tmux::install_command(os_release)` | `src/tmux.rs` | setup guide check plus the `langspan doctor` line (`cli`) |

**Single owners kept:**
- Session IDs stay `{source}.{host_session}`: `CLAUDE_CODE_HOST` plus the UUID.
- The workspace ID comes from the hook's own resolver. The `cli` layer calls `hook::workspace::resolve_workspace` (only `cli` can name `hook`) and passes the ID to the launcher. A second derivation splits the rule and can produce a `.w<hex>` ID that does not match the reservation.
- The window title format stays in `src/cli/live/term.rs::title`, extended with the waiting member.
- Messaging from the control pane calls the existing message command; no new path.
- Process groups and bounded execution reuse `src/process` and the bounded-runner pattern in `src/dispatch/host.rs::run_bounded_stdout`. If `tmux` is its second user, move it to `process` as a pure move.

**Command classes ([ADR 0039](../adr/0039-caller-authority.md)).** All new commands are `Coordination`, because the coordinator itself spawns nothing; the owner's `langspan` process runs `tmux`.
- A same-user caller can still send `ObserveSwarm` with a forged pane ID.
- Defense: every pane LangSpan creates gets the pane option `@langspan-swarm=<id>`.
- `stop` and the jump key re-read that option from `tmux` and act only when it matches.
- Stop reads its workspace's roster with `swarm_get`. The dashboard can omit live swarms to keep its response bounded.
- This goes in [the threat model](../security/threat-model.md#starting-a-swarm).

## 2. Key decisions

### 2.1 The `tmux` adapter, `src/tmux.rs`, `#[cfg(unix)]`

**The `Tmux` type:**
- It holds a target: `Private{socket_name}` or `Enclosing{session_id}`.
- It holds a timeout of 3 s per call.
- Each call runs `Command::new(tmux_path)` with argv, through the bounded runner, and returns a typed error that names the `tmux` command and its stderr. Output is cut to 4 KiB.

**Detecting the owner's `tmux`:**
- When `$TMUX` and `$TMUX_PANE` are set, run `tmux display-message -p -t $TMUX_PANE '#{session_id}'` through the owner's socket, which the environment variable names. Use `Enclosing`.
- Otherwise use `Private{ "langspan-" + sha256(state_dir)[..8] }` through `-L`.
  - `-L` puts the socket in `tmux`'s own `0700` `tmux-UID` directory.
  - `-S` inside the state directory can exceed macOS's 104-byte socket path limit.

**The private server:**
- Started with `tmux -L NAME -f /dev/null new-session -d -s langspan-<swarm> -x W -y H -e … -c ROOT -P -F '#{pane_id}' -- <langspan> swarm view <id>`, chained with `\;` to a fixed `PRIVATE_OPTIONS` list.
  - `-f /dev/null` means neither `~/.tmux.conf` nor `~/.config/tmux/tmux.conf` is read.
- `PRIVATE_OPTIONS`:
  - `escape-time 0`, `extended-keys on`, `set-titles on`, `set-titles-string '#{@langspan_title}'`
  - `remain-on-exit on`, `pane-border-status top`, `pane-border-format ' #{pane_title} '`
  - `status off`; `mouse on` (owner question e)
- Tests pin the list.
- Before a run, `TMUX` is removed from the child's environment.

**Inside the owner's `tmux`:**
- Run `new-window -t <session_id>: -n LangSpan -c ROOT -P -F '#{window_id} #{pane_id}' -- …`, then `split-window` for each agent.
- Only pane and window options are set: `set-option -p remain-on-exit on`, `@langspan-swarm`, `select-pane -T <name>`.
- No `-g`, no `bind`, no `source`.
- The window name carries the waiting flag through `rename-window`, which also turns `automatic-rename` off for that window only. Document this.

**Pane commands:**
- Passed as argv after `--` (`tmux` 3.x runs them without a shell), so a repository path with shell metacharacters is safe.
- Always `-e LANGSPAN_SWARM=<id> -e LANGSPAN_STATE_DIR=<abs> -e PATH=<our PATH>`.
  - In the owner's server a new window inherits the *server's* environment, which can lack our `langspan` or `claude`.
- `claude` is resolved to an absolute path from our own `PATH`.

**Other rules:**
- Version: `tmux -V` must be at least 3.2, for `new-session -e` and stable `-p` options (owner question f).
- A missing or older `tmux` stops with `install_command()`:
  - macOS: `brew install tmux`
  - Debian, Ubuntu and WSL: `sudo apt install tmux`
  - Fedora: `sudo dnf install tmux`
  - Arch: `sudo pacman -S tmux`
  - otherwise, the `tmux` install page as text
  - The distribution is read from `/etc/os-release` `ID`/`ID_LIKE`, a bounded read.
- Native Windows: `swarm start` refuses, citing [ADR 0055](../adr/0055-windows.md). The interface hides the start entry.
- Layout: the control pane on top, `main-horizontal` with a main pane height of 30%, and agents side by side below. Revisit in the recording (owner question e).

### 2.2 How a pane's session is known and registered before Claude's first hook

1. The CLI resolves the workspace the way the hook does.
2. It makes a `swarm_id` (`s` plus 8 hex) and one UUIDv4 per member from 16 bytes of `/dev/urandom`, formatted by hand with no new dependency.
3. It names members `claude-1` (the lead), `claude-2`, up to `claude-4`.
4. It sends `SwarmStart`. The core refuses when:
   - another swarm is live in that workspace;
   - there are more than 4 members;
   - a host is not in `SWARM_HOSTS = [CLAUDE_CODE_HOST]`, which the item 18 rule enforces;
   - the caller's environment has `LANGSPAN_SWARM`, checked by the CLI (no nested starts; slice 3 is the lead's add).
5. It writes `<state>/swarm/<id>/claude-settings.json` (`0600` in a `0700` directory) holding only the extra hooks:
   - `Notification`
   - `PreToolUse` with matcher `AskUserQuestion`
   - all run `"<abs langspan> hook claude-code"`
6. It creates panes and reports `ObserveSwarm{Started{member, pane_id, pid}}`, with the process ID from `#{pane_pid}`.
7. Claude starts, and its *installed* `SessionStart` hook runs. The existing `session.attach` registers `claude-code.<uuid>` with `headless=false`.
8. New `attach_swarm` then reads `LANGSPAN_SWARM` and sends `SwarmAttach{session_id, swarm_id}`. The core checks the reservation, records `SwarmMemberJoined`, and that `Brief` carries `swarm`.
9. Preflight refuses when Claude Code's hooks do not cover this workspace (reuse `install::detect::inspect`). A swarm settings file never re-adds LangSpan's admission hooks: two installs admit every edit twice.

### 2.3 Detecting "waiting on you" for Claude Code

The source is `src/hook/swarm.rs`. It is active only when `LANGSPAN_SWARM` is set, so hand-started sessions keep today's hot path.

| Host event | Waiting state |
| --- | --- |
| `Notification` `notification_type=permission_prompt` | `Permission` |
| `Notification` `elicitation_dialog`, or `PreToolUse` `AskUserQuestion` | `Question` |
| `Stop` (not `StopFailure`) | `Idle` |
| `Notification` `idle_prompt` | `Idle` (a backstop) |
| `UserPromptSubmit`, `PostToolBatch` | cleared |
| `SessionEnd` | cleared, and the member is marked `Exited` |

**Before parsing.** Capture real payloads from the installed Claude Code (2.1.33x) as `tests/golden/hook/claude-code-<ver>-swarm.txt`. Confirm three things:
- The `notification_type` names.
- When `Notification` fires for a permission prompt.
- That hooks from `--settings` add to the installed ones (flag-settings sources merge).

If permission `Notification` turns out to lag, add `PermissionRequest` to the settings file instead. The mapping table stays the same.

**Not joined.** The control pane computes `NotJoined` itself from `Started` older than 20 s with no `Joined`. The label reads: "claude-2 hasn't joined; it may be asking you to trust this folder or to sign in." This covers prompts that happen before any hook runs.

**Priority** for the flag and the jump key: `Permission`, then `Question`, then `NotJoined`, then the lead's `Idle`, then a worker's `Idle`. Ties go to the oldest first.

**Hook latency.** Swarm members pay one extra local round trip at `Stop`, `PostToolBatch` and `UserPromptSubmit`, within the 5 s hook timeout. The failure mode is graceful: the flag is stale, and editing is never blocked. A failed waiting call never changes the host's reply.

### 2.4 The task ledger

**Stored as events in the store, with state derived from them:**
- `TaskAdded{swarm_id, task_id (t1..t64), title ≤200 B, by, at_ms}`
- `TaskChanged{swarm_id, task_id, to, owner, evidence ≤400 B, reason ≤200 B, by, at_ms}`

The swarm owns the ledger, and the ledger is in `State.swarms[*].ledger`. There are at most 64 tasks per swarm. A swarm's ledger is kept until `compact` (retention J7); slice 3 settles the end of a run.

**Transitions (pure, property-tested):**

| From | To | Who may make the change |
| --- | --- | --- |
| `open` | `claimed` | the caller becomes owner |
| `claimed` | `blocked` (reason required) | the owner or the lead |
| `claimed` | `verified` (evidence required) | the owner or the lead |
| `claimed` | `open` (release) | the owner or the lead |
| `blocked` | `claimed` | the owner or the lead |
| `blocked` | `open` | the owner or the lead |
| `verified` | `done` | the lead only |
| any | `open` (reopen) | the lead only |

- Callers outside the swarm are refused (`NotSwarmMember`).
- Retries are idempotent through the request ID.

**Interface:**
- `langspan task add|claim|block|verify|done|reopen|list --session SESSION`. The `--session` convention matches `message --from`.
- No MCP tool in slice 2: it costs every Claude session input tokens. Agents run the CLI through Bash, and both paths call the same core command anyway. Revisit with the token measurements.

**What the brief and the briefing carry:**
- The brief names the `task` commands.
- Agent-written titles appear only in the normal briefing (P10, when a session rejoins after a restart) and in the run view.
- In both places they are labeled as text from agents and length-capped.

### 2.5 Protocol and schema

- No protocol version bump. The `CAPABILITIES` table grows from 51 to 53 entries, under its limit of 64.
  - `swarms`: `swarm_start`, `swarm_get`, `observe_swarm`, `swarm_attach`, `swarm_stop`, `observe_session_waiting`, the `swarm_*` and `session_waiting_observed` events, the dashboard's `swarms` and the briefing's `swarm`.
  - `task_ledger`: the task commands, events and outcome.
- Each capability has an entry in `docs/tables/capabilities/` and gets `gen-docs.py` run.
- No SQLite schema marker change: events are stored as JSON rows.
- Consequence: an earlier build stops on the new events, as the compatibility policy says. Release notes mention it.
- Each new `Command` needs a vector in `tests/quick/command_vectors.rs`, and `Outcome` vectors and `cli_transcript` cases are required by the compiler.
- `langspan_core::authority` gets a class for each command.
- The `docs/protocol/schema` spec is untouched; wake is not in it either.

## 3. Pull requests, WIP limits and parallelism

Slice 1 (the front-door draft, `cli`) must merge before P7. At most 5 pull requests are open, one of them the debt slot.

| PR | Contents | Hot component | Depends on | Runs in parallel with |
| --- | --- | --- | --- | --- |
| P1 docs | Threat-model section "Starting a swarm" (who may start one, fixed brief content, sessions keep the owner's settings, the private `tmux` server and owner-server rules, the pane ownership tag, cap 4, no network); usage page draft marked unavailable; roadmap issue #1146 | none | – | everything |
| P2 swarm core | `swarm.rs` with start, attach, observe, stop and waiting; `Briefing.swarm` and `Dashboard.swarms` fields; capability `swarms`; vectors; replay and property tests | protocol | – | P1, P3 |
| P3 `tmux` adapter | `src/tmux.rs`, the `namespaces.tsv` row, `install_command`, CI installing `tmux` on Linux and macOS (`check.yml`; `zizmor`), tests that require the tool | none (workflow file) | – | P1, P2 |
| P4 hook and brief | `hook/swarm.rs`, `attach_swarm`, the `Notification` parse in `claude_code.rs`, the waiting mapping, the brief render in `briefing/render.rs` plus goldens `tests/golden/briefing/swarm-{lead,member}.txt`, the real payload capture | briefing | P2 | P5, P6 |
| P5 ledger core | `ledger.rs`, capability `task_ledger`, vectors and properties | protocol | P2 merged | P4, P6 |
| P6 launcher | `src/swarm.rs`: preflight, IDs, settings file, layout, `ObserveSwarm`, attach (`exec tmux attach` or `select-window`), stop with the ownership tag check, remembered choice | none | P2, P3 | P4, P5 |
| P7 CLI | `swarm start`/`stop`/`view` (`view` opens the interface on a basic Swarm section), `task …`, help, `flags.rs`, `option_table`, `cli_golden`, transcripts | cli | slice 1, P5, P6 | P10 |
| P8 control pane | the swarm section's lanes, waiting flag, title and window name, jump key, Enter focuses a member's pane, message one member or all (`M`), Stop with confirmation, ledger progress, live tests | cli | P7, P4 | P10 |
| P9 start screen | Enter flow, remembered choice, cap, read-only scope and mode lines, `tmux`-missing screen, setup and `doctor` `tmux` check | cli | P8 | P10 |
| P10 ledger in briefing | tasks the session owns plus open tasks when it rejoins, labeled and capped | briefing | P4, P5 | P7 to P9 |
| P11 evidence | `tests/live/claude_swarm.rs` (ignored, the owner runs it), the recording under `docs/evidence/swarm-claude-code/`, the `IMPLEMENTATION_STATUS.md` row, the "available" wording; a "Verify swarms on a real host" issue labeled `real-host` | none | P9 | – |

Waves:
1. P1, P2, P3.
2. P4, P5, P6.
3. P7, then P8 and P10.
4. P9.
5. P11.

## 4. Test scenarios per unit (real things)

**P2 and P5, core** (`crates/langspan-core/tests`, `tests/replay.rs`, `decision_golden.rs`, `properties.rs`):
- Start, attach, joined, exited; replaying the same events gives the same state.
- Refused cases:
  - a second live swarm in the workspace
  - 5 members
  - host `codex` (`HostNotOffered`)
  - attach with an unreserved session, with the wrong workspace, or a second attach (idempotent, no new event)
- Waiting dedupe gives no event.
- Ledger property test: random command sequences never produce a transition outside the table. A worker can never mark a task `done`. `verified` without evidence is refused. A retried request ID gives one event.
- Mutation check: flip the lead-only `done` rule and the property fails.

**P3, `tmux`** (`tests/swarm/tmux.rs`):
- Real `tmux` with `TMUX_TMPDIR` set to a temporary directory, `TMUX` unset, and a unique `-L`. A `Drop` guard runs `kill-server`, and the test asserts no server is left.
- Private mode:
  - `show-options -g` equals the pinned options.
  - A `~/.tmux.conf` in a fake `HOME` holding a sentinel option is not applied.
  - A pane runs argv with spaces and `;` in the path, unharmed.
  - `-e` variables are visible in the pane (`printenv` into a file).
  - Panes carry `@langspan-swarm`.
- Enclosing mode:
  - Start an "owner" server with a configuration file and sentinel key bindings, set `TMUX` and `TMUX_PANE` to it, and run the window creation.
  - Assert one new window in the owner's session and no new server.
  - Assert `list-keys`, `show-options -g` and `show-options -s` are byte-identical before and after, and the configuration file's bytes are unchanged.
- Version parse: `tmux 3.8`, `3.2a`, `next-3.4`, `openbsd-7.4`.
- `install_command` table for `os-release` samples.
- Bounded call: a `tmux` stub on `PATH` that sleeps is cut at the timeout with a clear error.

**P4, hook:**
- Replay the captured real Claude payloads (`tests/golden/hook/claude-code-<ver>-swarm.txt`) through the binary against a real daemon in a temporary Git repository:
  - `SessionStart` with `LANGSPAN_SWARM` attaches and its reply contains the brief.
  - `Notification` `permission_prompt` gives `Permission`, `PostToolBatch` clears it, `Stop` gives `Idle`.
- Without the environment variable, none of these calls is made; count the events.
- Brief goldens for lead and member.
- A ledger title containing an injected instruction never appears in the brief bytes.
- The brief stays the same whatever the repository contains (run it in two different repositories).

**P6, launcher:**
- A fake `claude` on `PATH`: a small shell script in a temporary directory.
  - It records argv and environment.
  - It sends the captured `SessionStart`, with its `--session-id` filled in, to `$LANGSPAN_BIN hook claude-code`, then the `Notification` on a marker line on stdin.
  - It loops reading stdin.
- With real `tmux`, a real daemon and a temporary repository, `swarm start --lead claude-code --with claude-code --json` must:
  - report 2 members joined within 10 s;
  - show argv with `--session-id <reserved>` and `--settings <file>` and no bypass flag;
  - leave the settings file at mode `0600`;
  - produce a 3-pane layout.
- `swarm stop` stops exactly the tagged panes and leaves an untagged pane alone, even when `ObserveSwarm` named that pane (the forged pane case).
- Refusals:
  - `tmux` missing (empty `PATH` directory), with the exact install command in the error
  - a workspace not hooked
  - `LANGSPAN_SWARM` already set
  - `cfg(windows)` compile and refusal test in the Windows workflow

**P7, CLI:** rows in `option_table` for every new command and option, the `cli_golden` sample, `cli_transcript` cases for each new `Outcome`, and `task` exit codes.

**P8 and P9, interface:**
- `src/cli/live/tests.rs`, from seeded `Live` data:
  - a waiting `Permission` row ranks above a worker's `Idle`;
  - the jump key produces an `Effect::FocusPane(pane)`;
  - the title string names the member;
  - `Esc` during any notice responds at once;
  - `LANGSPAN_NO_ANIMATION` gives still frames;
  - the adversarial matrix: 0, 1 and 4 members, a 90-character name, 40 columns, monochrome, the coordinator disconnected.
- An integration test on a private socket:
  - Run `langspan swarm view` in a pane, send keys with `tmux send-keys`, and assert focus with `display -p '#{pane_id}'`.
  - Read the title with `display -p '#{@langspan_title}'`.
- Start screen keyboard path: Enter, pick, Enter, cancel with `Esc` before any spawn (no `tmux` server exists afterwards).

**Acceptance evidence required by the ADR for slice 2** (P11, `docs/evidence/swarm-claude-code/`):
- A fresh checkout with real `claude` panes joining, the brief received, a message exchanged between two agents, and stop. The coordinator's event log shows which operations each host performed.
- A permission prompt the owner answers in a pane, and one left waiting while the control pane flags it and the jump key reaches it.
- Runs inside and outside the owner's `tmux`, with `diff` of the owner's options, keys and configuration before and after.
- A real terminal recording (`asciinema` or a screen capture of the real build, labeled) with a keyboard-only path start to stop, and the same run with `LANGSPAN_NO_ANIMATION=1`.
- Detach and reattach, limits and "a full swarm" evidence belong to slices 3 and 5.

## 5. Owner questions

- **(a) Enter.** Today Enter inspects the selected row. Proposal: the Overview gets a first "Start a swarm" row, selected when nothing needs attention, plus a palette entry and the key `n`. Enter on that row opens the start screen. Accept, or does Enter always start a swarm from the home screen?
- **(b) Getting back to the control pane** from an agent pane on the private server. Options:
  - mouse clicks only;
  - `tmux`'s prefix `C-b` arrow keys;
  - a root-table key such as `F12`, which an agent's TUI might also want.
  - In the owner's `tmux`, their own navigation applies and nothing is bound.
- **(c) Pull a minimal stop and refuse-while-running into slice 2.** Recommended. Or does the slice keep strictly to the ADR text and let panes be closed by hand until slice 3?
- **(d) "Its output is recorded" (item 5).** Proposal for slice 2: record each member's Claude transcript *path* and turn-end events, not the pane's raw output (`pipe-pane` stores terminal bytes that can contain secrets). Accept?
- **(e) Private-server presentation.** Is `mouse on` acceptable, and is the layout right: control pane on top at 30%, agents side by side below?
- **(f) Minimum `tmux` 3.2**, which leaves out Ubuntu 20.04's 3.0a.
- **(g) Issues.** Which roadmap issue each slice-2 pull request says "Fixes" for. The ADR was "Proposed": does building slice 2 need its status changed first?

## 6. Decided in this plan

- No protocol version bump and no SQLite marker bump; two capabilities instead.
- The owner's `langspan` process starts the panes; the coordinator never runs `tmux`, so there is no new owner grant.
- `--session-id` is already used by `tests/live/claude_typed_intents.rs`; the reservation plus `SwarmAttach` follows the wake pattern.
- The swarm settings file adds only non-admission hooks, so the installed hooks stay unchanged and nothing is admitted twice.
- `-L` rather than `-S`, because of the socket path length limit.
- Pane commands as argv, never shell strings.
- `-e PATH` is passed explicitly for panes in the owner's `tmux` server.
- Not-joined panes are flagged, for the folder-trust and sign-in screens.
- The ledger is in the CLI only; agent text is kept out of the brief.
- No new dependency: UUIDs come from `/dev/urandom`.
- All agents share one checkout, as ADR item 5 requires; distinct worktrees stay distinct domains.

### Critical files for implementation

- `crates/langspan-core/src/wake.rs` (the pattern to follow for `swarm.rs`; also `command.rs`, `event.rs` and `sessions.rs` next to it)
- `src/hook/lifecycle.rs` (`attach_wake`, `SessionStart` and the `Stop` and `PostToolBatch` paths; `src/hook/workspace.rs` holds the workspace resolver)
- `crates/langspan-core/src/protocol.rs` (the `CAPABILITIES` table) and `tests/quick/command_vectors.rs`
- `src/cli/live.rs` (the interface slice 2 extends; also `src/cli/live/term.rs` and `src/cli/setup/native.rs::interactive`)
- `src/dispatch/host.rs` (the existing fixed host command lines and bounded runner) and `src/cli/run/option_table.rs`

## Owner decisions (2026-12-03)

- (a) Home screen: first row "Start a swarm" (selected when nothing needs attention); Enter on it opens the start screen; `n` and the command palette start one anywhere. Enter keeps inspecting other rows.
- (b) Back to the control pane on the private server: mouse and `tmux`'s own prefix; no extra root-table key. Inside the owner's `tmux`, their bindings apply.
- (c) Slice 2 includes a minimal `langspan swarm stop` and a Stop key with confirmation (only tagged panes), and refuses a second live swarm per workspace.
- (d) Recording: transcript path and turn ends only, no raw pane output (decided by the lead, not the owner).
- (e) Private server: `mouse on`; control pane on top at 30%, agents side by side below; revisit after the recording.
- (f) Minimum `tmux` 3.2 (lead's call).
- (g) One roadmap issue per slice (#1146 for slice 2); ADR 0063 moves to Accepted on the owner's go-ahead (lead's call).
