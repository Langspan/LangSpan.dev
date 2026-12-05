# Plan: the first additional swarm host

Refs #1152 and epic #1159 (architecture slice 3: member rebind, then one host through that operation). [ADR 0063](../adr/0063-start-a-crew-from-langspan.md) items 3 and 18. [Slice 3, section 2.3](0063-slice-3-panes-and-end.md) describes a later host with no `--session-id` and no reserved session ID. This slice keeps the reserved ID that `reserve` requires today. The owner test is that the new host needs only its adapter and host-specific evidence.

Codex goes first. Its `SessionStart` already reaches the shared lifecycle with a session ID and a workspace. The pane does not. After rebind lands, the adapter reports those facts and adds no membership or lifecycle rule.

## 1. Which host goes first

The choice is which host's hook facts already reach LangSpan.

- Codex `.codex/hooks.json` registers `SessionStart`, `UserPromptSubmit`, `Stop`, and `SessionEnd` (`src/install.rs:147`; the file is `src/install.rs:255`). `src/codex.rs:279` sends the body to `lifecycle_event`, the parser Claude uses. A resumed `codex exec` sends `SessionStart` with the same `session_id` (`fixtures/codex-2026-11-26/README.md`).
- `cursor-agent` `.cursor/hooks.json` registers `sessionStart`, `beforeSubmitPrompt`, and `sessionEnd` (`src/install.rs:148`; the file is `src/install.rs:256`). `sessionStart` reaches the adapter (`src/cursor.rs:163`). The retained `-p` capture has `workspace_roots` and no `cwd` (`fixtures/cursor-cli-2026.12.01-2cce722/session-start.json`), and `beforeSubmitPrompt` did not fire.
- `agy` `.agents/hooks.json` registers `SessionStart` and `PreInvocation` (`src/install.rs:151`; the file is `src/install.rs:258`). A resumed conversation sends no `SessionStart` (`src/antigravity.rs:38`). The stored ID is workspace-scoped (`src/antigravity.rs:221`), not the conversation ID. No session-end hook is installed.

Codex is the only one whose start, session ID, workspace, and session end enter the shared lifecycle with the host's own ID. `cursor-agent` is second. `agy` cannot rebind on resume, because the start fact never arrives.

## 2. Facts the Codex adapter reports

The adapter reports four facts into the existing `SwarmAttach`. It does not decide join or rebind.

- **Session start.** Present. `SessionStart` is a start (`src/hook/lifecycle.rs:69`), and `attach` runs only then (`src/hook/lifecycle.rs:281`, `src/hook/lifecycle.rs:325`). Captured on `codex exec` with `source` `startup` and `resume`. Not captured: the interactive interface in a tmux pane.
- **Session ID.** Present. The event's `session_id` must pass the host grammar (`src/hook/lifecycle.rs:85`). The fixture value is line 2 of `fixtures/codex-0.171.0/session-start.json`. The stored ID is `codex.<that value>`, with no rewrite. Missing as a launcher input: `src/swarm.rs:354` passes `--session-id` to `claude` only. Codex has no flag for a new session's ID.
- **Workspace.** Present. `cwd` is resolved before the session is registered (`src/hook/lifecycle.rs:91`, then `session.attach` at `src/hook/lifecycle.rs:305`). The fixture `cwd` is line 4 of the same session-start file. A linked worktree does not run that worktree's Codex hooks (`src/install.rs:286`).
- **Pane.** Missing. No Codex payload has a pane. `session-start.json` does not. After rebind, the shared hook reads `TMUX_PANE` from the hook process (`feat/1151-rebind`, `src/hook/swarm.rs:116`). No retained Codex capture shows that name.

The brief, when the join is accepted, is the shared `additionalContext` field (`src/hook/lifecycle.rs:547`). `SessionEnd` is already installed. It is what lets the core record `SessionEnded`. The adapter does not invent that exit.

## 3. What rebind already provides

On `feat/1151-rebind`, `SwarmAttach` takes the session ID, the member name from `LANGSPAN_SWARM_MEMBER`, and the pane from `TMUX_PANE`. The launcher on that branch sets the member name (`src/swarm.rs:359`). `pane_env_pairs` already sets `LANGSPAN_SWARM` (`src/tmux.rs:910`).

`rebind::attach` emits `SwarmMemberJoined` when the reserved ID matches. It emits `SwarmMemberRebound` when the named member's ID differs or the member has exited. `transfer` accepts that event only when the session is interactive in the swarm's workspace and is not a subagent, the host prefix matches, and the observed pane equals the recorded pane. The member is `Started` or `Joined` with a different ID, or `Exited` with `SessionEnded`. The core moves that member's task owners and refuses the replaced session. A hook that compared member state failed the source ratchet on that branch. The hook reports facts.

`reserve` still requires a session ID (`crates/langspan-core/src/swarm.rs:224`). The launcher keeps minting `codex.<id>` and records the pane as `Started` before the hook (`src/swarm.rs:369`). Codex's argv does not receive that ID. The first `SessionStart` carries a different ID, so the core rebinds a `Started` member. That is the existing `from != to` path.

Codex is not marked headless (`src/hook/tool_call.rs:38`). A lifecycle event with `agent_id` is already refused (`src/hook/lifecycle.rs:79`).

## 4. Evidence this host still needs

Run one real interactive Codex in a real tmux pane, in a main checkout, with hooks trusted at that resolved path. Record the version, the date, and the machine. Keep hook environment names, not values.

1. **Join.** Open the pane. The first `SessionStart` names `session_id` and `cwd`. The hook process has `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER`, and `TMUX_PANE`. The coordinator shows one rebound from the minted ID to that session, then the member joined, and the reply carries the brief.
2. **Rebind.** In that same pane, start a new session the way you do in the interface (Claude's `/clear`). Record the keystrokes. The new `SessionStart` has a new `session_id` and the same `TMUX_PANE`, and the task owner moves. A resume that keeps the ID does not rebind.
3. **Refusals.** On those IDs, the old session is refused, a different pane is refused, a session resolved to another workspace is refused, and a second member cannot take the same session.

`codex exec` does not meet this. The product pane is interactive. The adapter cannot tell `exec` from the interface.

## 5. Risks

A change outside the Codex adapter is a design failure. Report it. Do not add it to this slice.

- The hook process lacks `TMUX_PANE` or `LANGSPAN_SWARM_MEMBER`. Do not infer the member from the working directory or the process tree.
- The interface's new-session command sends no `SessionStart`, or it reuses `session_id`. Do not run `attach` on `UserPromptSubmit`.
- `transfer` is tightened so a `Started` member whose minted session never joined cannot rebind. Do not make `session_id` optional, and do not add a bind-at-join rule.
- Hooks do not run until that path is trusted ([Codex limits](../hosts/codex.md)). Do not pass a hook-trust bypass, and do not copy the headless worker command from `src/dispatch/host.rs`.
- The checkout is a linked worktree. Do not add a hook path so Codex can join there.

The offer gate is the existing `SWARM_HOSTS` list, and the launcher needs an argv that does not pass `--session-id` or a bypass flag. Those edits add no rule. `rebind.rs` stays as it lands.

Out of scope: waiting detection, a fixed first prompt, a socket allowance, `cursor-agent`, `agy`, and bypass mode.
