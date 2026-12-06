# Plan: ADR 0063 slice 4, Codex, `cursor-agent` and `agy` in a swarm

Refs #1142 and #1152. Implements slice 4 of [ADR 0063](../adr/0063-start-a-crew-from-langspan.md). This plan describes planned behavior; swarms are not yet built or released. It builds on [the slice 2 plan](0063-slice-2-swarm-start.md) and [the slice 3 plan](0063-slice-3-panes-and-end.md), and on the code slice 2 committed on `trunk` by 4 December 2026.

The flags below come from `--help` on this machine on 4 December 2026: `codex-cli 0.172.0`, `cursor-agent 2026.12.01-2cce722` and `agy 1.5.14`. Each is a version to capture, not a promise about later versions.

## 0. What is in and out of scope

**In slice 4:**
- Codex, `cursor-agent` and `agy` as swarm agents, each offered only after it passes its own acceptance evidence (ADR items 3 and 18).
- How each one's pane registers and is briefed before it acts (items 5 and 6).
- How each one's waiting on the owner is detected, or labeled as unknown (item 10).
- Each host as lead and as member.
- Codex commit permission stays [ADR 0062](../adr/0062-codex-worker-commit-permission.md)'s: swarm membership grants none (item 5).
- Mode "Your settings" only.

**Deferred:**
- Slice 5: Fully autonomous mode and each host's bypass flag. Section 2.6 names the flags so slice 5 has them.
- The Cursor and Antigravity editors: they keep joining through their existing hooks as sessions started by hand (item 3).
- Hermes: it has no swarm-capable terminal interface in the ADR's list.

**Boundary decision.** Each host is its own pull request series and its own `SWARM_HOSTS` entry. A host that fails its evidence ships nothing user-visible; the shared core change (section 2.1) ships with the first host that passes.

## 1. Each requirement mapped to modules

| Requirement | Pure core (`langspan-core`) | Adapter or application | Interface |
| --- | --- | --- | --- |
| A host is offered | `SWARM_HOSTS` in `crates/langspan-core/src/swarm.rs` gains `CODEX_HOST`, `CURSOR_HOST`, `ANTIGRAVITY_HOST` one at a time | `src/swarm.rs` host table | the start screen's picker and `--lead`/`--with` |
| Join without a caller-chosen session ID | `SwarmReservation.session_id: Option<String>`; `reserve` requires it only for hosts with `binds: Reserved`; join binds through the slice 3 pane rule | `src/hook/swarm.rs::attach` | – |
| Each host's command line | – | new `src/swarm/hosts.rs`: one `fn argv(host, member, root, settings) -> Vec<OsString>` table, next to `src/dispatch/host.rs` and reusing its home and sign-in checks | – |
| Each host's preflight | – | `src/swarm/hosts.rs::preflight`: installed hooks cover the workspace (`install::detect::inspect`), Codex hook trust, Cursor sign-in | start screen and `swarm start` errors |
| Waiting detection | `WaitKind` gains nothing; a `SwarmView` member gets `wait_source: Hooks | Inferred | Unknown` | `src/hook/swarm.rs::change` gains host rows; `src/swarm.rs` pane watcher infers | the lane shows "may be asking you" for inferred waits |
| The brief | unchanged `SwarmBrief` | `src/hook/codex.rs`, `src/hook/cursor.rs`, `src/hook/antigravity.rs` already put start context in each host's field (`additionalContext`, `additional_context`, `injectSteps`) | – |
| Reaching LangSpan from a sandboxed shell | – | Codex: a `-c` override that allows only the coordinator's socket directory (section 2.4) | – |

**Single owners kept:**
- Session IDs stay `{source}.{host_session}`, built by each adapter as today (`src/hook/codex.rs` from `session_id`, `src/hook/cursor.rs` from `conversation_id`, `src/hook/antigravity.rs` from `conversationId`).
- The installed hooks do admission. The swarm never adds admission hooks, for any host.
- The fixed host command lines live in one table. `src/dispatch/host.rs` keeps headless command lines for `dispatch`; the swarm table holds interactive ones. They share `check_config_dir`, `cursor_home` and `cursor_signed_in` through a pure move into `src/hosts/` when the swarm table is their second user.

## 2. Key decisions

### 2.1 Registering a pane whose session ID LangSpan can't choose

Claude Code takes `--session-id UUID`, so slice 2 reserves `claude-code.<uuid>` before the pane opens. None of the other three can be told its ID:

| Host | Can LangSpan choose the ID? | First hook that names the session | Source |
| --- | --- | --- | --- |
| Codex 0.172.0 | No. `codex resume [SESSION_ID]` only resumes; there is no option for a new session's ID. IDs are UUIDv7 (`fixtures/codex-0.171.0/session-start.json`). | `SessionStart` with `source: "startup"` in `codex exec` (`fixtures/codex-2026-11-26`). In the interactive interface: to capture. | `codex --help`, `codex resume --help` |
| `cursor-agent` 2026.12.01 | Partly. `cursor-agent create-chat` prints a new chat ID, and `--resume [chatId]` opens it. | `sessionStart` with `conversation_id` in `-p` runs (`fixtures/cursor-cli-2026.12.01-2cce722`). Whether `--resume` of a new chat sends `sessionStart`: to capture. | `cursor-agent --help`, `cursor-agent create-chat --help` |
| `agy` 1.5.14 | No. `--conversation ID` only resumes. | `SessionStart`, whose captured payload already carries `lastUserInput`: it fired with the first prompt. "A resumed conversation sends no SessionStart; its first prompt registers it" (`antigravity::VERIFIED`). | `agy --help`, `fixtures/antigravity-1.5.14` |

**Decision: bind at join, for all three.** The launcher reserves the member with `session_id: None` and the pane environment `LANGSPAN_SWARM=<id>`, `LANGSPAN_SWARM_MEMBER=<name>` (slice 3). The member's first hook that carries a session calls `attach`, which sends `SwarmAttach{swarm_id, session_id, member, pane_id}`. The core binds the reservation to that session when the member is unbound, the host prefix matches the reservation's host, and the pane matches when it is known. It records `SwarmMemberJoined` with the bound ID.

Two alternatives were rejected:
- `cursor-agent create-chat` before the pane opens would let Cursor use slice 2's reservation path. It adds a network call before every Cursor pane and depends on `--resume` sending `sessionStart`, which no capture shows. Keep it as an option if the capture shows binding at join failing for Cursor.
- Matching the session by the process tree (`#{pane_pid}` and the hook's parent process) is not portable, and hosts run hooks through shells.

**What `attach` needs that today's code lacks.**
- `src/hook/swarm.rs::attach` filters on `SWARM_HOSTS` and on `starting`. For `agy`, a resumed conversation's first event is `PreInvocation`, not `SessionStart`. `attach` must also run on the first prompt event of a session that is not yet a member: `PreInvocation` for `agy`, `UserPromptSubmit` for Codex, `beforeSubmitPrompt` for Cursor. One extra local call is made per prompt while `LANGSPAN_SWARM` is set and the session is unbound; the hook caches "bound" in the existing per-session hook state so later prompts make none.
- The hook must see `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE`. Each host runs hooks as child processes, but none documents what environment they get. Capture it per host (section 4). If a host strips these variables from its hooks, the hook can't tell a swarm pane from any other terminal, and that host is not offered until it passes them through. Guessing the member from the working directory would bind a hand-started session in the same checkout.

**Before the first turn.** ADR item 5 says each session is registered before its first turn, and item 6's brief is in its context before it acts.

| Host | Registered | Brief in context |
| --- | --- | --- |
| Claude Code | at launch (slice 2) | at launch |
| Codex | at its `SessionStart`: launch or the first prompt, as the capture shows | the same event, through `additionalContext` |
| `cursor-agent` | at `sessionStart` | the same event, through `additional_context` (`cursor::translate`) |
| `agy` | at the first prompt (`SessionStart` or `PreInvocation`) | the same event, through `injectSteps` |

A host that registers at its first prompt still receives the brief before the model acts, so item 6 holds. The control pane's not-joined flag (`JOIN_WAIT_MS`, 20 s) would fire for every such idle member, so it is computed per host: `joins: AtLaunch | AtFirstPrompt`. An `AtFirstPrompt` member that has not joined shows "Starts when it gets its first message", not a waiting flag.

**Starting a worker that joins at its first prompt.** Such a member does nothing until someone types into its pane. The launcher passes a fixed first prompt as the harness's own initial prompt argument (`codex [PROMPT]`, `cursor-agent [prompt...]`, `agy -i PROMPT`): "You are in a LangSpan swarm. Wait for a message from the lead." The text is fixed in LangSpan's source, like the brief. It makes the session start, register and read the brief at once. Owner question (a).

### 2.2 Each host's pane command

Pane commands are argv after `--`, with `-e LANGSPAN_SWARM`, `-e LANGSPAN_SWARM_MEMBER`, `-e LANGSPAN_STATE_DIR` and `-e PATH`, as in slice 2. Each program is resolved to an absolute path from LangSpan's own `PATH` (`tmux::resolve_program`). In "Your settings" mode none of the bypass or trust flags below is passed.

| Host | argv (Your settings) | Never passed in this mode |
| --- | --- | --- |
| Codex | `codex -C ROOT [-c ...socket allowance, section 2.4] FIRST_PROMPT` | `--dangerously-bypass-approvals-and-sandbox`, `--dangerously-bypass-hook-trust`, `-a never`, `-s danger-full-access`, `--approve-for-me`, `--worktree` |
| `cursor-agent` | `cursor-agent --workspace ROOT FIRST_PROMPT` | `--force`, `--yolo`, `--trust`, `--approve-mcps`, `--sandbox disabled`, `--worktree` |
| `agy` | `agy -i FIRST_PROMPT` with the pane's working directory set to `ROOT` | `--dangerously-skip-permissions`, `--mode auto`, `--remote-agent`, `--new-project` |

- `--worktree` on Codex and `cursor-agent` would put the agent in a different checkout. ADR item 5 and [AGENTS.md](../../AGENTS.md) keep every member in the shared checkout; distinct worktrees stay distinct admission domains.
- `agy --settings` takes session-only settings as JSON. Whether those settings can add hooks is to capture; slice 4 does not use it unless the capture shows a need (section 2.3).
- `cursor-agent` has no per-run settings flag. Its hooks come from `.cursor/hooks.json` in the project and in the home directory.

### 2.3 Detecting "waiting on you" per host

`src/hook/swarm.rs::change` maps Claude Code events today. Each host gets rows only for events a capture shows. Where no hook reports a permission prompt, the pane watcher infers it.

| Host | Permission | Question | Idle | Cleared |
| --- | --- | --- | --- | --- |
| Claude Code | `PermissionRequest` (slice 2) | `AskUserQuestion` | `Stop` | `UserPromptSubmit`, `PostToolBatch` |
| Codex | to capture: whether 0.172.0 has a permission hook event; otherwise inferred | none known | `Stop` (installed: `install.rs` lifecycle events `SessionStart`, `UserPromptSubmit`, `Stop`, `SessionEnd`) | `UserPromptSubmit`, `PostToolUse` |
| `cursor-agent` | inferred | none known | `stop`, once a capture shows it fires (today it is not installed: "Cursor's end-of-reply events are not registered until they are checked on a real host") | `beforeSubmitPrompt`, `postToolUse` |
| `agy` | inferred | none known | none: `Stop` requires a decision and is not installed (ADR 0035) | `PreInvocation`, `PostToolUse` |

**Inferred permission.** A `PreToolUse` (or `preToolUse`) that LangSpan admitted, with no matching post-tool event after 5 s, while the pane has printed nothing for 3 s (`#{pane_activity}` from `list-panes`, compared with the clock), shows as "may be asking you". The view marks it `wait_source: Inferred`, and the jump key still reaches it. The hook already records admissions, so the coordinator knows the open call. False positives are a long-running command that prints nothing; the label says "may".

**No idle signal.** An `agy` member's lane shows its last activity time instead of "idle". The not-joined and permission flags still work.

### 2.4 Reaching LangSpan from inside a sandbox

Agents run `langspan message`, `langspan task` and `langspan commit --mine` through their shell tool. The coordinator listens on a Unix socket in the state directory.

- Codex's default `workspace-write` sandbox blocks Unix sockets unless they are allowed. `dispatch` allows the state directory and the temporary directory with `-c permissions={...network={unix_sockets=...}}` (`src/dispatch/host.rs::codex`).
- In "Your settings" mode, every such call would stop at a Codex approval prompt in the pane.

**Recommended.** Pass one `-c` override that allows only the coordinator's socket directory, as `dispatch` does for a non-enrolled worker, and nothing else: no Git metadata writes, no other network. This narrows nothing the owner set and widens one path; the start screen says so ("Codex agents may reach LangSpan's socket"). Owner question (b).

`cursor-agent` and `agy` sandboxes are off unless the owner turned them on. If a capture shows a sandboxed shell can't reach the socket, the same question applies to them; neither has a documented per-path allowance, so the answer would be to name the limit in the start screen.

Agents can also call LangSpan through its MCP tools where the owner installed them. The MCP server is a child of the harness, outside its shell sandbox.

### 2.5 Preflight per host

`swarm start` and the lead's `swarm add` check, before a pane opens:

| Check | Codex | `cursor-agent` | `agy` |
| --- | --- | --- | --- |
| Program on `PATH` | yes | yes | yes |
| LangSpan hooks installed for this workspace (`install::detect::inspect`) | `.codex/hooks.json` or user hooks | `.cursor/hooks.json` or user hooks | `.agents/hooks.json` |
| Hooks will run | Codex trusts hooks per exact path; an untrusted hook set runs nothing (issue #1148). Find where 0.172.0 records trust, read it, and refuse with "Open Codex once in ROOT and approve LangSpan's hooks in /hooks." | Cursor asks to trust the workspace. Not checked; the not-joined flag names it. | none known |
| `features.hooks` | read from the owner's `config.toml`; if off, refuse and name the setting. Don't pass `--enable hooks` behind the owner's back. | – | – |
| Version captured | the version must be one with retained evidence, else the start screen says "not verified with Codex X" and the host stays off the picker | same | same |

Codex trusts hooks per exact path (the "edits not coordinated" briefing that LangSpan already gives names this). The pane's working directory is the workspace root as the hook resolver sees it, never a symbolic link to it.

### 2.6 Bypass flags for slice 5

Slice 5's Fully autonomous mode needs each host's bypass flag. Recorded here so its plan doesn't rediscover them: Codex `--dangerously-bypass-approvals-and-sandbox`; `cursor-agent --force` (alias `--yolo`); `agy --dangerously-skip-permissions`. Codex's `--dangerously-bypass-hook-trust` is a different thing: it runs hooks nobody approved, and no mode passes it.

### 2.7 Commits

Members commit with `langspan commit --mine`, as hand-started sessions do. A Codex member in its default sandbox can't write Git metadata. Unattended Codex commits need ADR 0062's workspace permission, granted by the owner through `dispatch worker-commit enable`, and its per-job channel; the swarm grants nothing. Without the permission, a Codex member's commit asks the owner in its pane, which is "Your settings" working as the ADR describes. The brief already says membership grants no commit permission; the Codex brief line adds "Ask the lead to commit for you when your commit is refused."

### 2.8 Protocol and schema

- `SwarmReservation.session_id` becomes optional, `#[serde(default)]`. Events slice 2 and slice 3 wrote replay unchanged.
- `reserve` keeps the `host.` prefix rule for reservations that name an ID.
- `swarms` capability unchanged in name; vectors for an unbound reservation and a bind at join.
- A per-host table, not new commands: no new `Command`, so the frozen decision check has nothing new to admit beyond changed goldens for `SwarmStart` with an unbound member, which need the owner's decision recorded on the pull request.

## 3. Pull requests, WIP limits and parallelism

Slice 3's Q2 and Q3 (end states and rebinding) must merge before R2. Each host's series is independent of the others once R2 merges.

| PR | Contents | Hot component | Depends on | Runs in parallel with |
| --- | --- | --- | --- | --- |
| R1 captures | `scripts/capture-swarm-host.sh HOST` (owner runs it): opens the host in a private `tmux` pane with the swarm variables, records every hook payload and the hook's environment names (not values), then the pane's screen at a permission prompt (`capture-pane -p`, kept only in the capture, reviewed before commit); fixtures `fixtures/codex-0.172.0-swarm/`, `fixtures/cursor-cli-2026.12.01-swarm/`, `fixtures/antigravity-1.5.14-swarm/` with READMEs | none | – | R2 |
| R2 core bind | optional `session_id`, bind at join, `joins` per host, `wait_source`, vectors, goldens, properties | protocol | slice 3 Q2, Q3 | R1 |
| R3 hook attach | `attach` on first prompt events, the "bound" cache, host rows in `change`, tests replaying R1's payloads | hook | R1 for the host, R2 | R4 |
| R4 host table | `src/swarm/hosts.rs` (argv, first prompt, preflight, Codex trust and socket allowance), the pure move of shared home checks into `src/hosts/` | none | R2 | R3 |
| R5 inferred waits | pane watcher inference, `src/cli/live` label "may be asking you" | cli | R4 | – |
| R6 Codex offered | `CODEX_HOST` in `SWARM_HOSTS`, evidence under `docs/evidence/swarm-codex/`, `IMPLEMENTATION_STATUS.md` row | protocol | R3, R4, R5, Codex evidence | R7, R8 |
| R7 `cursor-agent` offered | `CURSOR_HOST`, Cursor `stop` hook added to its install once captured, evidence under `docs/evidence/swarm-cursor-cli/` | protocol | the same, Cursor evidence | R6, R8 |
| R8 `agy` offered | `ANTIGRAVITY_HOST`, evidence under `docs/evidence/swarm-antigravity/` | protocol | the same, `agy` evidence | R6, R7 |
| R9 docs | threat-model rows: the per-host flags never passed, the Codex socket allowance, the fixed first prompt; usage page per host | none | R6 | – |

Waves:
1. R1, R2.
2. R3, R4.
3. R5.
4. R6, R7, R8, each when its host passes.
5. R9.

## 4. Test scenarios per unit (real things)

**R1, captures (owner runs them on a real, signed-in host).** For each host, in a fresh temporary checkout with LangSpan's hooks installed and trusted by hand:
- The hook events from launch through the first prompt, a permission prompt answered, an idle prompt, and the pane closed. Record whether `SessionStart` fires before the first prompt in the interactive interface.
- The names of environment variables each hook process sees; the test asserts `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE` are present.
- Codex: whether a permission hook event exists in 0.172.0, and where hook trust is persisted.
- `cursor-agent`: whether `stop` fires in the interactive interface; whether `--resume` of a new chat sends `sessionStart`.
- `agy`: whether `--settings` can add a hook; what `SessionStart` and `PreInvocation` carry on a first prompt given with `-i`.

**R2, core:** reserve an unbound Codex member; the first `SwarmAttach` from `codex.<uuid>` binds it; a second session in the same pane is refused unless slice 3's rebind rule applies; a `cursor.` session can't bind a Codex member; a bound member can't be bound again by a session from another pane. Property: no session is bound to two members, and no member to two live sessions. Replay equals decision.

**R3, hook:** replay each host's captured payloads through the binary against a real daemon in a temporary repository, with the swarm variables set:
- The first event that names the session binds it, and that reply carries the brief in the host's own field (`additionalContext` for Codex, `additional_context` for Cursor, `injectSteps` for `agy`).
- A second prompt makes no attach call (count the requests).
- Without `LANGSPAN_SWARM`, no swarm call is made.
- The waiting rows from the capture set and clear the state.

**R4, host table:** a fake program per host on `PATH`, recording argv and environment, with real `tmux` and a real daemon:
- `swarm start --lead claude-code --with codex` opens two panes; Codex's argv has `-C ROOT`, the socket allowance and the first prompt, and none of the never-passed flags (assert on the full list from section 2.2).
- Preflight refusals: hooks missing, Codex hooks untrusted (a fixture of the trust record), `features.hooks` off, Cursor signed out (a fake `cursor-agent status`).
- The pane's working directory equals the resolved workspace root.

**R5, inferred waits:** with the fake host holding a `PreToolUse` open and printing nothing, the lane shows "may be asking you" after 5 s; printing a line clears it; a post-tool event clears it.

**Acceptance evidence required by the ADR, per host before it is offered** (item 18 and "Acceptance evidence"), under `docs/evidence/swarm-HOST/`:
- In a fresh checkout, the real agent opened in a `tmux` pane, joining the run, receiving the brief, exchanging a message with another agent in the swarm, and stopping. The coordinator's event log shows which operations the host performed: bind, brief, message sent and read, waiting changes, exit.
- The host as a member under a Claude Code lead, and as lead with a Claude Code member.
- A permission prompt in that host's pane that the owner answers, and one left waiting while the control pane flags it (by hook or inferred, labeled which) and the jump key reaches it.
- For Codex: a commit refused without ADR 0062's permission, and the lead committing for it.
- The host's version, the date, the machine and the owner's settings that mattered (sandbox, approval policy), as the [evidence rules](../engineering.md#evidence) ask.

## 5. Owner questions

- **(a) A fixed first prompt for hosts that join at their first prompt.** Recommended: pass "You are in a LangSpan swarm. Wait for a message from the lead." as the host's own initial prompt, so the member registers and reads the brief at once. Without it, the member stays outside the swarm until someone types into its pane.
- **(b) The Codex socket allowance in "Your settings".** Recommended: pass one `-c` override that allows only LangSpan's socket directory, and say so on the start screen. Alternative: pass nothing, and every `langspan` call from a Codex member asks the owner.
- **(c) Inferred permission waits.** Recommended: show them, labeled "may be asking you", for hosts with no permission hook. Alternative: show no waiting flag for those hosts and say so in the picker.
- **(d) `agy` without an idle signal.** Recommended: offer `agy` once its evidence passes, with the lane showing last activity instead of "idle". Alternative: hold `agy` until it has an idle event.
- **(e) Order.** Recommended: Codex first (the owner's most common second agent, and the trust and socket questions are known), then `cursor-agent`, then `agy`.

## 6. Decided in this plan

- Every non-Claude host binds at join through the slice 3 member variable and pane; `cursor-agent create-chat` is kept as a fallback only.
- `attach` runs on the first prompt event too, for hosts that send no `SessionStart` before it.
- No swarm passes a bypass, trust, worktree or hook-trust flag in "Your settings"; slice 5 owns bypass.
- Waits a host doesn't report are inferred only from an open admitted tool call plus pane silence, and labeled as inferred.
- Each host is offered in its own pull request after its own evidence.

### Critical files for implementation

- `crates/langspan-core/src/swarm.rs` (`SWARM_HOSTS`, `reserve`, `SwarmReservation`, `brief`, `views`)
- `src/hook/swarm.rs` (`attach`, `change`, `observe`) and `src/hook/lifecycle.rs`
- `src/hook/codex.rs`, `src/hook/cursor.rs` (`translate`), `src/hook/antigravity.rs` (`VERIFIED`)
- `src/install.rs` (each host's `lifecycle_events` and hook files) and `src/install/detect.rs`
- `src/dispatch/host.rs` (`codex`, `cursor_home`, `cursor_signed_in`, `check_config_dir`)
- `src/tmux.rs` (`resolve_program`, `PaneSpec`)
