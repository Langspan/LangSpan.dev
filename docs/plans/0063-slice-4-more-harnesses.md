# Plan: ADR 0063 slice 4, Codex, `cursor-agent` and `agy` in a swarm

Refs #1142 and #1152. Implements slice 4 of [ADR 0063](../adr/0063-start-a-crew-from-langspan.md). This plan describes planned behavior; swarms are not yet built or released. It builds on [the slice 2 plan](0063-slice-2-swarm-start.md) and [the slice 3 plan](0063-slice-3-panes-and-end.md), and on the code slice 2 committed on `trunk` by 4 December 2026.

R1 must verify the flags below on the builds it captures. The planned capture versions are `codex-cli 0.172.0`, `cursor-agent 2026.12.01-2cce722` and `agy 1.5.14`.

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

**Boundary decision.** Each host is its own pull request series and its own `SWARM_HOSTS` entry. Offer each host only after its join contract is settled (section 2.1) and its acceptance evidence passes.

## 1. Each requirement mapped to modules

| Requirement | Pure core (`langspan-core`) | Adapter or application | Interface |
| --- | --- | --- | --- |
| A host is offered | `SWARM_HOSTS` in `crates/langspan-core/src/swarm.rs` gains `CODEX_HOST`, `CURSOR_HOST`, `ANTIGRAVITY_HOST` one at a time | `src/swarm.rs` host table | the start screen's picker and `--lead`/`--with` |
| Reserve and join a pane | `SwarmReservation.session_id` is required. Codex uses the existing rebind. Cursor and `agy` depend on separate R1 captures (section 2.1). | The launcher mints the ID. `src/hook/swarm.rs::attach` reports the observed session, member and pane. | – |
| Each host's command line | – | new `src/swarm/hosts.rs`: one `fn argv(host, member, root, settings) -> Vec<OsString>` table, next to `src/dispatch/host.rs` and reusing its home and sign-in checks | – |
| Each host's preflight | – | `src/swarm/hosts.rs::preflight`: installed hooks cover the workspace (`install::detect::inspect`), Codex hook trust, Cursor sign-in | start screen and `swarm start` errors |
| Waiting detection | `WaitKind` gains nothing; a `SwarmView` member gets `wait_source: Hooks | Inferred | Unknown` | `src/hook/swarm.rs::change` gains host rows; `src/swarm.rs` pane watcher infers | the lane shows "may be asking you" for inferred waits |
| The brief | unchanged `SwarmBrief` | `src/hook/codex.rs`, `src/hook/cursor.rs`, `src/hook/antigravity.rs` already put start context in each host's field (`additionalContext`, `additional_context`, `injectSteps`) | – |
| Reaching LangSpan from a sandboxed shell | – | Codex preflight reads the effective sandbox (section 2.4) | start-screen warning when the sandbox blocks the socket |

**Single owners kept:**
- Each adapter owns the ID it reports. Codex uses `session_id`, Cursor uses `conversation_id`, and `src/hook/antigravity.rs::scoped_session` scopes `conversationId` to the workspace.
- The installed hooks do admission. The swarm never adds admission hooks, for any host.
- The fixed host command lines live in one table. `src/dispatch/host.rs` keeps headless command lines for `dispatch`; the swarm table holds interactive ones. They share `check_config_dir`, `cursor_home` and `cursor_signed_in` through a pure move into `src/hosts/` when the swarm table is their second user.

## 2. Key decisions

### 2.1 Registering a pane whose session ID LangSpan can't choose

**Default (option 2).** LangSpan mints the session ID at launch and reserves the member with that ID. The existing rebind stays. For Codex the launcher reserves `codex.<uuid>` and waits for the coordinator to acknowledge the member, pane and PID before releasing the pane. Codex has no new-session ID flag. Its `SessionStart` reports Codex's actual ID, and the core can rebind the started member in the recorded pane. The interactive capture still has to verify that sequence. See [the first additional host plan, sections 3–5](1152-first-additional-host.md#5-risks) and the [Codex exec fixture](../../fixtures/codex-2026-11-26/README.md).

Cursor and `agy` qualify for option 2 separately. For each, retain a launch that accepts the supplied ID and the first hook payload in which LangSpan sees that same ID. While the evidence is inconclusive, the host's join contract stays open and its join is not implemented.

- **Cursor: open.** The 2026.12.01-2cce722 CLI fixture (removed with [Cursor support](../adr/0032-cursor-adapter.md)) shows `sessionStart` with a `conversation_id` from a print-mode run. R1 must check whether `--new-session-id` accepts a supplied UUID and whether the first hook reports that UUID.
- **agy: open pending capture.** The [1.5.14 fixture](../../fixtures/antigravity-1.5.14/README.md) records a new conversation's `SessionStart` and a resumed conversation's first `PreInvocation`. R1 must check whether `--conversation` reserves an unknown ID and which `conversationId` the first hook reports in a fresh pane. The [adapter](../../src/hook/antigravity.rs) scopes the observed conversation to its workspace.

**Exception for agy only.** Land [ADR 0063’s first-hook binding rule for agy](../adr/0063-start-a-crew-from-langspan.md#first-hook-binding-for-agy) before implementing the agy join.

**What the hook must report.**
- Codex attaches on `SessionStart`. For Cursor and agy, use the first event established by R1 and the host's settled join contract. Where that event is a prompt, cache a successful attach in the existing per-session hook state so later prompts make no extra call.

- The hook must see `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE`. Each host runs hooks as child processes, but none documents what environment they get. Capture it per host (section 4). If a host strips these variables from its hooks, the hook can't tell a swarm pane from any other terminal, and that host is not offered until it passes them through. Guessing the member from the working directory would bind a hand-started session in the same checkout.

**Before the first turn.** ADR item 5 says each session is registered before its first turn, and item 6's brief is in its context before it acts.

| Host | Registered | Brief in context |
| --- | --- | --- |
| Claude Code | at launch (slice 2) | at launch |
| Codex | at interactive `SessionStart` after pane acknowledgement (timing to capture) | the same event, through `additionalContext` |
| `cursor-agent` | open pending R1 | `additional_context` if the join succeeds (`cursor::translate`) |
| `agy` | open pending R1 and, for the exception, ADR 0063 | `injectSteps` if the join succeeds |

A host that registers at its first prompt still receives the brief before the model acts, so item 6 holds. The control pane's not-joined flag (`JOIN_WAIT_MS`, 20 s) would fire for every such idle member, so it is computed per host: `joins: AtLaunch | AtFirstPrompt`. An `AtFirstPrompt` member that has not joined shows "Starts when it gets its first message", not a waiting flag.

**Starting a worker that joins at its first prompt.** Such a member does nothing until someone types into its pane. The launcher passes a fixed first prompt as the harness's own initial prompt argument (`codex [PROMPT]`, `cursor-agent [prompt...]`, `agy -i PROMPT`): "You are in a LangSpan swarm. Wait for a message from the lead." The text is fixed in LangSpan's source, like the brief. It makes the session start, register and read the brief at once. The launcher passes this argument only once retained evidence shows that the host joins at its first prompt. See the decision in section 5 (a).

### 2.2 Each host's pane command

Pane commands are argv after `--`, with `-e LANGSPAN_SWARM`, `-e LANGSPAN_SWARM_MEMBER`, `-e LANGSPAN_STATE_DIR` and `-e PATH`, as in slice 2. Each program is resolved to an absolute path from LangSpan's own `PATH` (`tmux::resolve_program`). In "Your settings" mode none of the bypass or trust flags below is passed.

| Host | argv (Your settings) | Never passed in this mode |
| --- | --- | --- |
| Codex | `codex --no-daemon` | `--dangerously-bypass-approvals-and-sandbox`, `--dangerously-bypass-hook-trust`, `-a never`, `-s danger-full-access`, `--approve-for-me`, `--worktree` |
| `cursor-agent` | `cursor-agent --workspace ROOT` | `--force`, `--yolo`, `--trust`, `--approve-mcps`, `--sandbox disabled`, `--worktree` |
| `agy` | `agy -i FIRST_PROMPT` with the pane's working directory set to `ROOT` | `--dangerously-skip-permissions`, `--mode auto`, `--remote-agent`, `--new-project` |

Codex and `cursor-agent` get the fixed first prompt only once a retained join-timing capture shows that the host joins at its first prompt (section 5, decision (a)).

- `--worktree` on Codex and `cursor-agent` would put the agent in a different checkout. ADR item 5 and [AGENTS.md](../../AGENTS.md) keep every member in the shared checkout; distinct worktrees stay distinct admission domains.
- `agy --settings` takes session-only settings as JSON. Whether those settings can add hooks is to capture; slice 4 does not use it unless the capture shows a need (section 2.3).
- `cursor-agent` has no per-run settings flag. Its hooks come from `.cursor/hooks.json` in the project and in the home directory.

### 2.3 Detecting "waiting on you" per host

`src/hook/swarm.rs::change` maps Claude Code events today. Each host gets rows only for events a capture shows. The pane watcher infers waits only for hosts with no permission hook. See the decision in section 5 (c).

| Host | Permission | Question | Idle | Cleared |
| --- | --- | --- | --- | --- |
| Claude Code | [`PermissionRequest` (2.1.336)](../../fixtures/claude-code-2.1.336-swarm/permission-request-bash.json) | `AskUserQuestion` | `Stop` | `UserPromptSubmit`, `PostToolBatch` |
| Codex | [`PermissionRequest` (0.174.0)](../evidence/swarm-host-codex/wait.json) | none known | `Stop` (installed: `install.rs` lifecycle events `SessionStart`, `UserPromptSubmit`, `Stop`, `SessionEnd`) | `UserPromptSubmit`, `PostToolUse` |
| `cursor-agent` | use the captured permission hook, or infer if a permission prompt produces no hook | none known | `stop`, once a capture shows it fires (today it is not installed: "Cursor's end-of-reply events are not registered until they are checked on a real host") | `beforeSubmitPrompt`, `postToolUse` |
| `agy` | infer; [1.5.25 emitted no permission hook](../evidence/swarm-host-agy/README.md#permission-idle-and-exit-6-december-2026) | none known | `Stop` on Auto completion, no idle hook after denial; LangSpan does not install `Stop` (ADR 0035) | `PreInvocation`, [`PreToolUse` (admission)](../../src/hook/antigravity.rs#L200), `PostToolUse` |

**Inferred permission.** Land R5 with the first of R7 (Cursor) or R8 (`agy`) whose permission-prompt capture shows no permission hook. The watcher tracks each eligible call in three states.

- **Open.** Start the call clock when the watcher first sees an admitted `PreToolUse` (or `preToolUse`) with no matching post-tool event. Enter inferred wait when the call is at least 5 s old and the pane has been silent for at least 3 s, measured by `#{pane_last_output_time}` from `list-panes` (tmux 3.8).
- **Inferred wait.** The lane shows "may be asking you", marks the wait as inferred and lets the owner jump to the pane. A quiet command can also meet both thresholds. Pane output hides the label and returns the call to open. Each write restarts only the silence clock.
- **Retired.** From either state, retire the call on its matching post-tool event or on agy's next `PreInvocation` or `PreToolUse`. A retired call never shows the label again. A newly admitted call starts its own clock. The admission lease needs no schema change.

For agy, the lane behaves as follows.

- **Denial before 5 s.** If agy takes its next step before both thresholds hold, the call retires without showing the label. After a denial, agy prints "What should Antigravity CLI do instead?" and fires no further hook (no `Stop`). It is waiting for the person's next instruction. Once the call is at least 5 s old and the pane has been silent for at least 3 s, "may be asking you" signals that real wait. Agy's next `PreInvocation` or `PreToolUse` retires the call. See [Permission, idle and exit (6 December 2026)](../evidence/swarm-host-agy/README.md#permission-idle-and-exit-6-december-2026).
- **Denial after 5 s.** A prompt silent for 3 s already shows the label. Denial output hides it. Silence can bring it back after 3 s if the call is still open. Agy's next step retires the denied call.
- **Pending prompt with redraws.** Each redraw hides the label while output flows. After 3 s of silence the label returns for the same call, provided it is at least 5 s old. This repeats until the matching post-tool event or agy's next step.

The watcher sends `ObserveSessionWaiting` with the optional field `wait_source = inferred`. The client checks `fits_with` first. The command still requires only `swarms`, even when it carries the field. The client sends `wait_source` only to a daemon granting `swarm_wait_source`. Following R2a, `for_capabilities` strips the field otherwise. A pre-R5 daemon can grant `swarm_observations` and still reject the unknown command field.

**No idle signal.** An `agy` member's lane shows its last activity time instead of "idle". The not-joined and permission flags still work.

### 2.4 Reaching LangSpan from inside a sandbox

Agents run `langspan message`, `langspan task` and `langspan commit --mine` through their shell tool. The coordinator listens on a Unix socket in the state directory.

**Superseded on 6 December 2026.** The owner replaced the proposed socket override. With no active permissions profile, a single `-c` allowance for the `langspan` profile had no effect. Codex reported that any `-c` forces embedded mode. See the [Codex socket capture](../evidence/swarm-host-codex-socket/README.md).

Pass no sandbox or permission flags to Codex. Preflight reads the effective sandbox from `sandbox_mode` and any per-launch setting. LangSpan supplies none. For `workspace-write` or `read-only`, the start screen says Codex members can't reach LangSpan under that sandbox and explains how the owner can allow socket access in their own config. Launch proceeds.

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
| Version captured | Offer the host on any version. Use a bounded `--version` probe. If the version has no retained evidence, the start screen says "`not verified with <Host> <version>`". A probe failure warns and still allows launch (section 5 (f)). | same | same |

Codex trusts hooks per exact path (the "edits not coordinated" briefing that LangSpan already gives names this). The pane's working directory is the workspace root as the hook resolver sees it, never a symbolic link to it.

### 2.6 Bypass flags for slice 5

Slice 5's Fully autonomous mode needs each host's bypass flag. Recorded here so its plan doesn't rediscover them: Codex `--dangerously-bypass-approvals-and-sandbox`; `cursor-agent --force` (alias `--yolo`); `agy --dangerously-skip-permissions`. Codex's `--dangerously-bypass-hook-trust` is a different thing: it runs hooks nobody approved, and no mode passes it.

### 2.7 Commits

Members commit with `langspan commit --mine`, as hand-started sessions do. A Codex member in its default sandbox can't write Git metadata. Unattended Codex commits need ADR 0062's workspace permission, granted by the owner through `dispatch worker-commit enable`, and its per-job channel; the swarm grants nothing. Without the permission, a Codex member's commit asks the owner in its pane, which is "Your settings" working as the ADR describes. The brief already says membership grants no commit permission; the Codex brief line adds "Ask the lead to commit for you when your commit is refused."

### 2.8 Protocol and schema

- `SwarmReservation.session_id` stays required. `reserve` checks its host prefix.
- Codex uses the existing `SwarmAttach`, join and rebind events, and `swarms` capability. The default path needs no reservation schema or command change. Existing events and vectors replay as before.
- Any agy protocol changes depend on section 2.1's capture and the separate ADR decision.

## 3. Pull requests, WIP limits and parallelism

Slice 3's Q2 and Q3 (end states and rebinding) precede R2. Codex can proceed independently of the Cursor and agy captures.

| PR | Contents | Hot component | Depends on | Runs in parallel with |
| --- | --- | --- | --- | --- |
| R1 captures | `scripts/capture-swarm-host.sh HOST` (owner runs it): opens the host in a private `tmux` pane with the swarm variables, records every hook payload and the hook's environment names (not values), then the pane's screen at a permission prompt (`capture-pane -p`, kept only in the capture, reviewed before commit); fixtures `fixtures/codex-0.172.0-swarm/`, `fixtures/cursor-cli-2026.12.01-swarm/`, `fixtures/antigravity-1.5.14-swarm/` with READMEs | none | – | R2 |
| R2 core bind | Launch-minted ID and existing rebind for Codex, `joins` per host, `wait_source`, replay and refusal tests | protocol | slice 3 Q2, Q3. Cursor and agy joins each need a conclusive R1 capture. The agy exception also needs the landed ADR 0063 change. | R1 for work independent of its captures |
| R3 hook attach | `attach` on the host's verified event, cache successful prompt attach, host rows in `change`, tests replaying R1's payloads | hook | R1 for the host, its R2 join contract | R4 |
| R4 host table | `src/swarm/hosts.rs` (argv, first prompt, preflight, Codex trust and sandbox warning, built after the version warning), the pure move of shared home checks into `src/hosts/` | none | R2 | R3 |
| R5 inferred waits (land with the first host that needs them) | pane watcher inference, `src/cli/live` label "may be asking you". Register `swarm_wait_source` for `ObserveSessionWaiting.wait_source` in `CAPABILITIES` with since-version `None` and its own [ADR 0037](../adr/0037-protocol-capabilities.md) table row in `docs/tables/capabilities/swarm_wait_source.txt`. | cli, protocol | R4 and a Cursor or `agy` capture showing a permission prompt without a permission hook | – |
| R6 Codex offered | `CODEX_HOST` in `SWARM_HOSTS`, evidence under `docs/evidence/swarm-codex/`, `IMPLEMENTATION_STATUS.md` row | protocol | R3, R4, Codex evidence. The Codex 0.174.0 permission hook covers the wait without R5 ([capture](../evidence/swarm-host-codex/wait.json), [replay](../../tests/swarm_launch/codex_replay.rs)). | R7, R8 |
| R7 `cursor-agent` offered | `CURSOR_HOST`, Cursor `stop` hook added to its install once captured, evidence under `docs/evidence/swarm-cursor-cli/` | protocol | R3, R4, Cursor evidence. R5 unless the permission-prompt capture shows a permission hook. | R6, R8 |
| R8 `agy` offered | `ANTIGRAVITY_HOST`, evidence under `docs/evidence/swarm-antigravity/` | protocol | R3, R4, `agy` evidence. The permission-prompt capture showed no permission hook, so R5 lands with R8. | R6, R7 |
| R9 docs | Threat-model rows name the per-host flags never passed. LangSpan passes no sandbox or permission flags to Codex. Document the start-screen warning for a sandbox that blocks the socket and how the owner can allow access in their config. Launch proceeds. Only for hosts with no permission hook, label inferred waits "may be asking you" and visibly mark them as inferred. Document the fixed first prompt from LangSpan's source, passed only to hosts whose retained capture shows they join at their first prompt. No user or lead text in argv. Usage page per host | none | R6 | – |

Waves:
1. R1 and the independent parts of R2. Each host follows the dependencies in the table.
2. R3, R4.
3. R6, R7 and R8, each when its host passes. Land R5 with whichever of R7 or R8 first needs inference according to its permission-prompt capture.
4. R9.

## 4. Test scenarios per unit (real things)

**R1, captures (owner runs them on a real, signed-in host).** For each host, in a fresh temporary checkout with LangSpan's hooks installed and trusted by hand:
- The hook events from launch through the first prompt, a permission prompt answered, an idle prompt, and the pane closed. Record whether `SessionStart` fires before the first prompt in the interactive interface.
- The names of environment variables each hook process sees; the test asserts `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE` are present.
- Codex: whether a permission hook event exists in 0.172.0, and where hook trust is persisted.
- `cursor-agent`: record the build, whether `--new-session-id` accepts the supplied UUID and the first hook's `conversation_id` for comparison. Check whether `stop` fires in the interactive interface.
- `agy`: check `--conversation` with an unknown ID and record the first hook of a fresh pane for the ID comparison in section 2.1. Check whether `--settings` can add a hook and what `SessionStart` and `PreInvocation` carry with `-i`.

**R2, core.**
- Reserve a Codex member with a minted `codex.<uuid>`. Check that the reservation requires an ID with the right prefix. After the pane is acknowledged, its Codex `SessionStart` with a different ID uses the existing rebind. Refuse the replaced session, a different host or pane, and a session in another workspace. No session belongs to two members and no member has two live sessions. Replay equals decision.
- Cursor and agy each need the R1 evidence in section 2.1 before their join tests can assert option 2.
- **Conditional agy exception tests, after ADR 0063 lands.** (1) Give the first hook one matching pane reservation and assert that it binds. (2) Give it two reservations that could match and assert that both stay unbound.

**R3, hook:** replay each host's captured payloads through the binary against a real daemon in a temporary repository, with the swarm variables set:
- For each settled join contract, the verified event reports the host's session and pane. A successful join returns the brief in the host's own field (`additionalContext` for Codex, `additional_context` for Cursor, `injectSteps` for `agy`).
- A second prompt makes no attach call (count the requests).
- Without `LANGSPAN_SWARM`, no swarm call is made.
- The waiting rows from the capture set and clear the state.

**R4, host table:** a fake program per host on `PATH`, recording argv and environment, with real `tmux` and a real daemon:
- `swarm start --lead claude-code --with codex` opens two panes. Check Codex's argv against section 2.2, including the absence of sandbox and permission flags. For both `workspace-write` and `read-only`, check that the start screen names the sandbox, explains how the owner can allow access in their config, and lets launch proceed.
- Preflight refusals: hooks missing, Codex hooks untrusted (a fixture of the trust record), `features.hooks` off, Cursor signed out (a fake `cursor-agent status`).
- The pane's working directory equals the resolved workspace root.

**R5, inferred waits.** Use a fake host and a fake pane clock. Admit a call at 0 s. For each agy next-step check, run once with `PreInvocation` and once with a new `PreToolUse`.

- **Early denial.** Print "Interrupted" at 4 s without a post event. Send the next step immediately and check that the lane still has no label after 3 s of silence. Repeat without the next step. Check that "may be asking you" is absent at 6 s and appears at 7 s, when the call is at least 5 s old and the pane has been silent for 3 s. Send the next `PreInvocation` or `PreToolUse` and check that the label disappears and stays gone after another 3 s of silence.
- **Late denial.** Leave the prompt silent. Check that the label is absent at 4 s and visible at 5 s. Print the denial at 6 s and check that the label hides immediately. Send the next step and advance 3 s. The denied call stays retired.
- **Pending prompt.** Leave the prompt silent until the label appears at 5 s. Redraw at 6 s and 8 s. Check that the label hides at 6 s, stays hidden through 10 s and returns at 11 s. Send the matching post-tool event and check that the label stays gone after another 3 s of silence.
- **Hosts with permission hooks.** For Claude Code and Codex separately, hold an admitted `PreToolUse` open with a silent pane for 9 s. Check that the lane never shows "may be asking you". Send `PermissionRequest` and check that the lane reports a hook-sourced permission wait.

Run the protocol downgrade test with each older grant set: `swarms` alone, and `swarms` plus `swarm_observations`. Neither grants `swarm_wait_source`. In both cases, assert that `fits_with` returns true for `ObserveSessionWaiting` carrying `wait_source = inferred`. Then apply `for_capabilities` and compare the serialized command with the released wire shape, which contains only `session_id` and `waiting` alongside the command tag.

**Acceptance evidence required by the ADR, per host before it is offered** (item 18 and "Acceptance evidence"), under `docs/evidence/swarm-HOST/`:
- In a fresh checkout, the real agent opened in a `tmux` pane, joining the run, receiving the brief, exchanging a message with another agent in the swarm, and stopping. The coordinator's event log shows which operations the host performed: bind, brief, message sent and read, waiting changes, exit.
- The host as a member under a Claude Code lead, and as lead with a Claude Code member.
- A permission prompt in that host's pane that the owner answers, and one left waiting while the control pane flags it (by hook or inferred, labeled which) and the jump key reaches it.
- For Codex: a commit refused without ADR 0062's permission, and the lead committing for it.
- agy launched with -i FIRST_PROMPT registers and receives the brief
- The host's version, the date, the machine and the owner's settings that mattered (sandbox, approval policy), as the [evidence rules](../engineering.md#evidence) ask.

## 5. Owner questions

- **(a) A fixed first prompt for hosts that join at their first prompt.** Decided 6 December 2026: pass the fixed text from LangSpan's source ("You are in a LangSpan swarm. Wait for a message from the lead.") as the host's own startup prompt. Use it only for hosts recorded as `joins: AtFirstPrompt` on retained evidence. Codex waits for its join timing capture. Never pass user or lead text in argv.
- **(b) The Codex socket allowance in "Your settings".** Superseded by the owner on 6 December 2026. The single `-c` allowance had no effect without an active permissions profile, and any `-c` forces embedded mode. Pass no sandbox or permission flags. For an effective sandbox of `workspace-write` or `read-only`, show the socket warning and the owner's config remedy from section 2.4. Launch proceeds. See the [Codex socket capture](../evidence/swarm-host-codex-socket/README.md).
- **(c) Inferred permission waits.** Decided 6 December 2026: show them, labeled "may be asking you" and visibly marked as inferred, only for hosts with no permission hook.
- **(d) `agy` without an idle signal.** Recommended: offer `agy` once its evidence passes, with the lane showing last activity instead of "idle". Alternative: hold `agy` until it has an idle event. Still open: waits for agy's capture (6 December 2026).
- **(e) Order.** Recommended: Codex first (the owner's most common second agent, and the trust and socket questions are known), then `cursor-agent`, then `agy`.
- **(f) Version gate.** Decided 6 December 2026: offer the host on any version. When its version has no retained evidence, the start screen says "`not verified with <Host> <version>`". Nothing is removed from the picker. Use a bounded `--version` probe. A probe failure warns and does not block launch.

## 6. Decided in this plan

- Codex uses a launch-minted reservation and the existing rebind. Cursor and agy remain open until their own captures settle the ID question. The conditional agy exception requires a separate landed ADR change (section 2.1).
- Codex attaches on `SessionStart`. A host that first reports its session at the prompt needs that event verified before implementing its join.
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
