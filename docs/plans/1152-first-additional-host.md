# Plan: the first additional swarm host

Refs #1152 and epic #1159 (architecture slice 3: member rebind, then one host through that operation). [ADR 0063](../adr/0063-start-a-crew-from-langspan.md) items 3 and 18. [Slice 3, section 2.3](0063-slice-3-panes-and-end.md) describes a later host with no `--session-id` and no reserved session ID. This slice keeps the reserved ID that `reserve` requires today. The owner test is that Codex adds no membership or lifecycle rule. Codex still needs its adapter, host-specific evidence, and launcher edits for preflight, binary, member name, and session prefix.

Codex goes first. Its `SessionStart` already reaches the shared lifecycle with a session ID and a workspace. The pane does not. Rebind has landed. The Codex adapter reports those facts and adds no membership or lifecycle rule.

## 1. Which host goes first

The choice is which host's hook facts already reach LangSpan.

- Codex `.codex/hooks.json` registers `SessionStart`, `UserPromptSubmit`, `Stop`, and `SessionEnd` (`src/install.rs:147`; the file is `src/install.rs:255`). `src/hook/codex.rs:279` sends the body to `lifecycle_event`, the parser Claude uses. A resumed `codex exec` sends `SessionStart` with the same `session_id` (`fixtures/codex-2026-11-26/README.md`).
- `cursor-agent` `.cursor/hooks.json` registers `sessionStart`, `beforeSubmitPrompt`, and `sessionEnd` (`src/install.rs:148`; the file is `src/install.rs:256`). `sessionStart` reaches the adapter (`src/hook/cursor.rs:163`). The retained `-p` capture has `workspace_roots` and no `cwd` (`fixtures/cursor-cli-2026.12.01-2cce722/session-start.json`), and `beforeSubmitPrompt` did not fire.
- `agy` `.agents/hooks.json` registers `SessionStart` and `PreInvocation` (`src/install.rs:151`; the file is `src/install.rs:258`). A resumed conversation sends no `SessionStart` (`src/hook/antigravity.rs:38`). The stored ID is workspace-scoped (`src/hook/antigravity.rs:221`), not the conversation ID. No session-end hook is installed.

Codex is the only one whose start, session ID, workspace, and session end enter the shared lifecycle with the host's own ID. `cursor-agent` is second. `agy` cannot rebind on resume, because the start fact never arrives.

## 2. Facts the Codex adapter reports

The adapter reports four facts into the existing `SwarmAttach`. It does not decide join or rebind.

- **Session start.** Present. `SessionStart` is a start (`src/hook/lifecycle.rs:69`), and `attach` runs only then (`src/hook/lifecycle.rs:281`, `src/hook/lifecycle.rs:325`). Captured on `codex exec` with `source` `startup` and `resume`. Not captured: the interactive interface in a tmux pane.
- **Session ID.** Present. The event's `session_id` must pass the host grammar (`src/hook/lifecycle.rs:85`). The fixture value is line 2 of `fixtures/codex-0.171.0/session-start.json`. The stored ID is `codex.<that value>`, with no rewrite. Missing as a launcher input: `src/swarm.rs:354` passes `--session-id` to `claude` only. Codex has no flag for a new session's ID.
- **Workspace.** Present. `cwd` is resolved before the session is registered (`src/hook/lifecycle.rs:91`, then `session.attach` at `src/hook/lifecycle.rs:305`). The fixture `cwd` is line 4 of the same session-start file. A linked worktree does not run that worktree's Codex hooks (`src/install.rs:286`).
- **Pane.** Missing. No Codex payload has a pane. `session-start.json` does not. The shared hook reads `TMUX_PANE` from the hook process (`src/hook/swarm.rs:116`). No retained Codex capture shows that name.

The brief, when the join is accepted, is the shared `additionalContext` field (`src/hook/lifecycle.rs:547`). `SessionEnd` is already installed. It is what lets the core record `SessionEnded`. The adapter does not invent that exit.

## 3. What rebind already provides

`SwarmAttach` takes the session ID, the member name from `LANGSPAN_SWARM_MEMBER`, and the pane from `TMUX_PANE`. The launcher sets the member name (`src/swarm.rs:359`). `pane_env_pairs` sets `LANGSPAN_SWARM` (`src/tmux.rs:910`).

`rebind::attach` emits `SwarmMemberJoined` when the reserved ID matches. It emits `SwarmMemberRebound` when the named member's ID differs or the member has exited. `transfer` accepts that event only when the session is interactive in the swarm's workspace and is not a subagent, the host prefix matches, and the observed pane equals the recorded pane. The member is `Started` or `Joined` with a different ID, or `Exited` with `SessionEnded`. The core moves that member's task owners and refuses the replaced session. A hook that compared member state failed the source ratchet on `feat/1151-rebind`. The hook reports facts.

`reserve` still requires a session ID (`crates/langspan-core/src/swarm.rs:231`). The launcher mints `claude-code.<uuid>` (`src/swarm.rs:248`). `split_pane` starts the host (`src/swarm.rs:345`) before `apply_swarm_layout` (`src/swarm.rs:364`) and `ObserveSwarm::Started` (`src/swarm.rs:369`). Until the coordinator applies that observation, the member stays `Reserved` and has no pane. `transfer` refuses that member (`crates/langspan-core/src/swarm/rebind.rs:90`, `crates/langspan-core/src/swarm/rebind.rs:99`). `from != to` rebinds a member that is already `Started` or `Joined` (`crates/langspan-core/src/swarm/rebind.rs:97`).

Codex is not marked headless (`src/hook/tool_call.rs:38`). A lifecycle event with `agent_id` is already refused (`src/hook/lifecycle.rs:79`).

## 4. Evidence this host still needs

Run one real interactive Codex in a real tmux pane, in a main checkout, with hooks trusted at that resolved path. Record the version, the date, and the machine. Keep hook environment names, not values.

1. **Join.** Open the pane. The first `SessionStart` names `session_id` and `cwd`. The hook process has `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER`, and `TMUX_PANE`. When `Started` is already recorded, the coordinator shows one rebound from the minted ID to that session, then the member joined, and the reply carries the brief. A `SessionStart` that arrives earlier is refused.
2. **Rebind.** In that same pane, start a new session the way you do in the interface (Claude's `/clear`). Record the keystrokes. The new `SessionStart` has a new `session_id` and the same `TMUX_PANE`, and the task owner moves. A resume that keeps the ID does not rebind.
3. **Refusals.** On those IDs, the old session is refused, a different pane is refused, a session resolved to another workspace is refused, and a second member cannot take the same session.

`codex exec` does not meet this. The product pane is interactive. The adapter cannot tell `exec` from the interface.

## 5. Risks

On 5 December 2026 the owner approved one shared launcher change. The tmux
adapter holds every agent pane, including Claude Code, until the swarm
application receives the coordinator's acknowledgement of that member, pane
and PID. Review and land this gate separately before offering Codex. Rebind
and membership rules stay with the core.

- The hook process lacks `TMUX_PANE` or `LANGSPAN_SWARM_MEMBER`. Do not infer the member from the working directory or the process tree.
- The interface's new-session command sends no `SessionStart`, or it reuses `session_id`. Do not run `attach` on `UserPromptSubmit`.
- `transfer` is tightened so a `Started` member whose minted session never joined cannot rebind. Do not make `session_id` optional, and do not add a bind-at-join rule.
- The host can send `SessionStart` after `split_pane` (`src/swarm.rs:345`) and before `ObserveSwarm::Started` (`src/swarm.rs:369`). `apply_swarm_layout` runs in that window (`src/swarm.rs:364`). The member is still `Reserved` and has no pane. `transfer` refuses the rebind (`crates/langspan-core/src/swarm/rebind.rs:90`, `crates/langspan-core/src/swarm/rebind.rs:99`). Do not assume the first hook sees a `Started` member.
- Hooks do not run until that path is trusted ([Codex limits](../hosts/codex.md)). Do not pass a hook-trust bypass, and do not copy the headless worker command from `src/dispatch/host.rs`.
- The checkout is a linked worktree. Do not add a hook path so Codex can join there.

The launcher hardcodes four Claude choices. Preflight calls `hooked` (`src/swarm.rs:232`). That function checks `Vendor::ClaudeCode` (`src/swarm.rs:654`). The binary is `claude` (`src/swarm.rs:233`). Each member name is `claude-` plus its number (`src/swarm.rs:246`). The session ID starts with `claude-code.` (`src/swarm.rs:248`). `strip_prefix` removes that prefix before `--session-id` (`src/swarm.rs:342`). `SWARM_HOSTS` contains `claude-code` (`crates/langspan-core/src/swarm.rs:10`). The launcher refuses any other host (`src/swarm.rs:226`). Codex needs those four choices to follow the member's host. The Codex argv must not pass `--session-id` (`src/swarm.rs:354`) or a bypass flag. Those edits add no membership rule. `rebind.rs` stays as it landed.

Out of scope: waiting detection, a fixed first prompt, a socket allowance, `cursor-agent`, `agy`, and bypass mode.
