# Plan: ADR 0063 slice 3, the lead's panes, leaving, reattaching and the end of a run

Refs #1142 and #1151. Implements slice 3 of [ADR 0063](../adr/0063-start-a-crew-from-langspan.md). This plan describes planned behavior; swarms are not yet built or released. It builds on [the slice 2 plan](0063-slice-2-swarm-start.md) and on what slice 2 committed on `trunk` by 4 December 2026: the swarm core, the task ledger, the `tmux` adapter and the member hooks. The launcher (`src/swarm.rs`, slice 2 P6) and the CLI (`src/cli/swarm.rs` and `src/cli/task.rs`, P7) were in progress at that date; this plan names the functions it needs from them.

## 0. What is in and out of scope

**In slice 3:**
- The lead adds an agent, which opens as a new pane, up to the cap (ADR item 8).
- Only the lead adds agents, so delegation can't recurse (item 8).
- Closing an agent's pane removes that agent from the swarm, and the lead is told (item 8).
- A wait on another session's held edit stays time-bounded, and the lead is told when it expires (item 8).
- A member whose session restarts in its own pane rejoins the swarm (item 9, "a restarted session rejoins").
- Detach and reattach: closing the terminal leaves the swarm working, and `langspan` reattaches, inside and outside the owner's `tmux` (item 11).
- The end of a run: panes stay open for review until the owner closes them; Stop ends every agent process (item 11).
- Sessions started by hand show in the control pane as outside participants (item 12).
- Claude Code only, mode "Your settings", as in slice 2.

**Deferred:**
- Slice 4: Codex, `cursor-agent` and `agy`. This slice's rejoin binding is the mechanism slice 4 uses for hosts without a caller-chosen session ID (section 2.3).
- Slice 5: how far a run goes, the protected-check rule, autonomy modes, limits, pause and the report. Slice 3's end of a run records a reason that slice 5 extends.
- Adding a running hand-started session to a swarm: deferred by the ADR (item 12 and "Revisit when").

**Boundary decision 1.** Item 12 is in no slice of the ADR's list. It goes here because it is the other half of "who is in the swarm": a hand-started session in the swarm's workspace must look different from a member, or the owner can't tell which pane a waiting flag names.

**Boundary decision 2.** A run that has ended no longer blocks a new swarm in its workspace. Its panes stay for review, tagged with the old swarm's ID, and `langspan swarm stop SWARM` still closes them.

## 1. Each requirement mapped to modules

The layers follow [the architecture module map](../architecture.md#module-map) and `scripts/ratchets/namespaces.tsv`.

| Requirement | Pure core (`langspan-core`) | Adapter or application | Interface |
| --- | --- | --- | --- |
| The lead asks for another agent | `Command::SwarmAdd{swarm_id, by, host}` in `crates/langspan-core/src/swarm.rs`: the caller must be the joined lead; the live member count must stay at most `MAX_SWARM`; reserves a member in a new `Requested` state with a name and, for Claude Code, a session ID | – | `langspan swarm add --session SESSION --host HOST` in `src/cli/swarm.rs` |
| The pane opens | `ObserveSwarm{Started}` as today (`SwarmStep::Started`); a new `SwarmStep::Unstarted{member, reason}` closes a request that could not open | `src/swarm.rs`: the control pane's process opens requested panes through `Tmux::split_pane` and `Tmux::apply_swarm_layout` (`src/tmux.rs`) | the control pane (`src/cli/live/swarm.rs`, slice 2 P8) |
| A closed pane removes its member | `SwarmStep::Exited` and `Event::SwarmMemberExited`, which exist; a new `exit_reason` (`pane_closed`, `session_ended`, `stopped`) | `src/swarm.rs`: a pane watcher reads `list-panes -F '#{pane_id} #{pane_dead} #{@langspan-swarm}'` | – |
| The lead is told | `swarm::notices(state, session)`: fixed-text lines for members that left, requests that did not open and held-edit waits that expired since the lead's last briefing | `src/briefing/render.rs` renders them in the lead's briefing | – |
| A member's tasks when it leaves | `ledger.rs`: `SwarmMemberExited` releases the member's `claimed` and `blocked` tasks to `open` with reason "owner left the swarm" | – | run view shows the release |
| Rejoin after a restart | `SwarmAttach` gains `member: Option<String>` and `pane_id: Option<String>`; the core rebinds a member whose pane matches to the new session | `src/hook/swarm.rs::attach` reads `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE` | – |
| Detach and reattach | `Swarm.tmux: SwarmTmux` (private socket name and session, or the owner's session and window ID), recorded at start | `src/swarm.rs::reattach`, reusing `Tmux::select_window` and an `exec` of `tmux -L NAME attach-session -t SESSION` | bare `langspan` and `langspan swarm attach` (`src/cli/swarm.rs`) |
| End of a run | `Command::SwarmEnd{swarm_id, by, reason}`; `Swarm.ended: Option<SwarmEnd{reason, at}>`; `live_in` becomes "running" (not ended and not stopped) | – | `langspan swarm end --session LEAD`, an End key in the control pane |
| Stop ends every agent process | `SwarmStop` as today | `src/swarm.rs::stop` kills each tagged pane's process group, then the window or private session | `langspan swarm stop [SWARM]` |
| Outside participants | `SwarmView.outside: Vec<String>`: sessions active in the swarm's workspace that are not members | – | a labeled "Outside the swarm" group in the control pane |

**Single owners kept:**
- The coordinator still spawns nothing. The owner's `langspan swarm view` process in the control pane is the only process that opens panes after the start (section 2.1).
- The membership rule stays in `swarm.rs`. The ledger reads it through `membership()` in `crates/langspan-core/src/ledger.rs`, as now.
- The pane ownership tag `@langspan-swarm` (`tmux::SWARM_PANE_OPTION`) stays the only proof that LangSpan made a pane. `Tmux::kill_swarm_pane` and `Tmux::focus_swarm_pane` check it today.
- Notices to the lead go through the briefing, which already owns text a session receives at its hooks.

**Command classes ([ADR 0039](../adr/0039-caller-authority.md)).** `SwarmAdd` and `SwarmEnd` are `Coordination`. A same-user caller can name any session ID, so the lead check is cooperative, like the ledger's lead-only `done`. The threat model gains the rows in section 2.7.

## 2. Key decisions

### 2.1 Who opens the lead's new panes

The lead's harness runs `langspan swarm add` through its shell tool. Two designs were compared.

| | A: the lead's command runs `tmux` | B: the lead's command records a request; the control pane opens it |
| --- | --- | --- |
| `tmux` access | The lead's shell needs the `tmux` socket. A sandboxed harness (Codex `workspace-write`, slice 4) can't reach it without a prompt. | Only the owner's `langspan swarm view` process runs `tmux`, as at the start. |
| Environment | The pane inherits the lead's environment, including anything the lead set. | The control pane builds the pane environment from the same fixed list as the launcher. |
| Failure | A crashed lead command can leave a pane without a reservation. | A request without a pane expires and the lead is told. |
| Survives detach | Yes | Yes: the control pane runs inside the `tmux` server. |

**Decision: B.** `SwarmAdd` reserves the member in state `Requested`. The control pane's process polls its dashboard (it already reads `Dashboard.swarms` once a second), sees the request and opens the pane with the same `PaneSpec` builder the launcher uses (`src/swarm.rs`). It reports `ObserveSwarm{Started}`, or `Unstarted{reason}` when `tmux` fails.

- A request that is still `Requested` after 30 s becomes `Unstarted{reason: "not_opened"}` when the next view is computed, the way `SwarmMember::wait` computes `NotJoined` after `JOIN_WAIT_MS` today. The lead's next briefing says so.
- If the control pane was closed, nothing opens a pane. `langspan swarm add` checks that the control pane's pane is alive (`pane_swarm_tag` on the recorded control pane ID) and refuses at once with "The control pane is closed; reattach with `langspan` to add agents."
- The new pane goes into the same window, and `apply_swarm_layout` runs again. Five panes (control plus four agents) stay usable at 160 × 45; below 120 columns the layout falls back to `tiled`. Revisit in the recording (owner question b).

**Cap.** `MAX_SWARM = 4` counts members that are `Requested`, `Reserved`, `Started` or `Joined`. Exited members don't count. A run can therefore have more than four members over its life. The member list is capped at 16 per swarm so `swarm::views`' byte budget (390 + 345 per member) stays inside one frame; a seventeenth add is refused with "This swarm has had 16 members; end the run and start another."

**Only the lead adds.** `SwarmAdd` refuses a caller that is not the joined lead (`not_swarm_lead`). The CLI also refuses when `LANGSPAN_SWARM` is unset, so a hand-started session gets a clear message instead of a core refusal. A member's add is refused, which keeps delegation one level deep.

**Hosts.** `host` must be in `SWARM_HOSTS`, which slice 4 grows.

### 2.2 Closing a pane removes its member

Three signals can say a member has gone. Each one ends in the same `SwarmMemberExited` event, and the core records it once.

| Signal | Source | Reason |
| --- | --- | --- |
| `SessionEnd` from the harness | `swarm::session_exit` (exists) | `session_ended` |
| The pane's process exited (`#{pane_dead}` is 1; the private server and owner windows set `remain-on-exit on`) | the pane watcher in the control pane | `pane_closed` |
| The pane is gone (the owner closed it with the prefix key, or killed the window) | the pane watcher: a recorded pane ID absent from `list-panes` | `pane_closed` |

- The pane watcher runs in the control pane's process every 2 s, as one bounded `tmux list-panes -s` call (3 s timeout, 4 KiB, from `src/tmux.rs`). It reports only panes whose `@langspan-swarm` tag matches.
- A dead pane stays visible for review because `remain-on-exit` is on. Its member is exited; the pane closes with the run's Stop or when the owner closes it.
- On exit, the ledger releases the member's `claimed` and `blocked` tasks to `open` with the reason "owner left the swarm". Without this, a task stays claimed by a session that can never act, and only the lead's `reopen` frees it. The release is derived inside `apply` from the exit event, so replay gives the same ledger.

**The lead is told.** `swarm::notices` lists exits, unopened requests and expired held-edit waits since the lead's last delivered briefing, as fixed text with member names only:
- "claude-3 left the swarm: its pane closed. Its 2 claimed tasks are open again."
- "The agent you asked for did not open: the control pane is closed."
- "claude-2's wait for src/auth/session.ts ended after 120 s without the edit."

The lead reads them at its next hook, like any briefing. Pushing them into an idle lead is section 2.6.

**The lead leaves.** If the lead's pane closes, the run has no lead. The run doesn't end on its own: the control pane flags "The lead has left" as a `Question` wait on the swarm, and the owner can end the run or stop it. Choosing a new lead is out of scope (owner question c).

### 2.3 Rejoin after a restart

A member's session ID can change while its pane lives: `/clear` in Claude Code starts a new session, and a crash followed by `claude --resume` in the same pane can give a new process with the old ID (issue #1147). Today `SwarmMemberJoined` refuses an exited member, and attach matches only the reserved session ID.

**Decision.** The launcher and the control pane set `LANGSPAN_SWARM_MEMBER=<name>` in each pane next to `LANGSPAN_SWARM`. `src/hook/swarm.rs::attach` sends `SwarmAttach{swarm_id, session_id, member, pane_id}`, with `pane_id` from `TMUX_PANE`. The core accepts it when:
1. `session_id` is the member's reserved ID (today's rule), or
2. the member's recorded pane equals `pane_id`, the session is interactive in the swarm's workspace, and the member is not `Requested`. The core records `SwarmMemberRebound{member, from, to}`, moves the member to `Joined`, and moves tasks owned by `from` to `to`.

- The pane check is cooperative, like every same-user check ([ADR 0039](../adr/0039-caller-authority.md)). It prevents an accident, such as a second harness started by hand in a swarm pane, from taking a member's place when it runs in another pane.
- An exited member whose pane is gone can't rejoin; the lead adds a new member.
- Slice 4 reserves members of hosts without `--session-id` with no session ID, and they join through rule 2 on their first hook.
- `attach` runs today only when `starting` is true. A Claude `/clear` sends `SessionStart` with `source: "clear"`, which already counts as starting.

### 2.4 Detach and reattach

**Record where the swarm runs.** `SwarmStarted` gains `tmux: SwarmTmux`, one of:
- `Private{socket, session}` from `tmux::private_socket_name` and `tmux::session_name`;
- `Enclosing{session_id, window_id}`, the owner's session and the window the launcher opened.

It also gains `control_pane: String`. Both are recorded by the launcher's `ObserveSwarm{Opened{..}}`, a new `SwarmStep`, because the start command is sent before `tmux` runs.

**Reattach.**
- Bare `langspan` (the front door, slice 1) checks for a running or ended swarm in the resolved workspace before it opens the interface. When one exists, Enter on a first row "Return to swarm s1a2b3c4" reattaches; it is selected by default.
- `langspan swarm attach [SWARM]` does the same without the interface.
- Private: the process `exec`s `tmux -L SOCKET attach-session -t SESSION`, with `TMUX` removed. Exec, not a child, so the owner's terminal belongs to `tmux` and closing it detaches again.
- Inside the owner's `tmux`: `Tmux::select_window` on the recorded window. If the owner is in a different `tmux` server than the one recorded, the command says which server holds the swarm and stops.
- Outside `tmux` with an `Enclosing` swarm: the command prints `tmux attach -t SESSION` for the owner to run. LangSpan never attaches to the owner's server for them, because that server's configuration and bindings are the owner's.

**What survives what.**

| Event | Agents | Swarm record | Reattach |
| --- | --- | --- | --- |
| The terminal closes | keep running inside `tmux` | unchanged | works |
| The coordinator restarts | keep running; their hooks fail open until it is back | replayed from the store; `started_wall_ms` keeps the join deadline | works |
| The `tmux` server ends (reboot, `kill-server`) | gone | members still `Joined` until checked | `attach` finds no server, reports `ObserveSwarm{Exited}` for each member with reason `server_gone`, and ends the run with reason `server_gone` |

The last row is a reconciliation, not a guess: `attach` and the control pane both run `has-session` before acting, and only a definite "no server" or "no such session" changes state.

### 2.5 The end of a run

Slice 2 has one terminal state, `stopped`. The ADR separates two outcomes: a run that ends keeps its panes for review, and Stop ends every agent process.

**States.** `Running` → `Ended{reason, at}` → `Stopped`, and `Running` → `Stopped`.

| Transition | Who | What happens to panes |
| --- | --- | --- |
| End (`SwarmEnd`) | the lead (`langspan swarm end --session LEAD --summary TEXT`), the owner (End key), or the core when the last member exits | Nothing. Agents stay at their prompts for review. The control pane shows "Run ended: REASON" and keeps the lanes. |
| Stop (`SwarmStop`) | the owner (`langspan swarm stop`, Stop key) | Each tagged pane's process group gets `SIGTERM`, then `SIGKILL` after 5 s; then `kill-pane` for each, and `kill-session` for a private session. |

- `reason` is `lead_ended`, `owner_ended`, `all_left`, `server_gone`, and in slice 5 the limits and how-far reasons. The summary from the lead is agent text: at most 400 bytes, shown labeled in the run view, never in a brief.
- The lead may end a run only when no task is `claimed` or `blocked`. Otherwise the command lists those tasks. The owner can always end or stop.
- An ended swarm refuses `SwarmAdd`, ledger changes and waiting reports, as a stopped one does today (`next` refuses events after `stopped`). It accepts `SwarmMemberExited` and `SwarmStop`, so the pane watcher keeps the record true while panes are reviewed.
- `live_in` returns only a running swarm, so an ended swarm no longer blocks a new start (boundary decision 2). The front door lists ended swarms whose panes are still open, newest first, at most 3.
- Retention: a stopped swarm's record and ledger stay until `compact` (J7), as slice 2 decided.

**Stop ends every agent process.** Slice 2's stop kills tagged panes with `Tmux::kill_swarm_pane`. `kill-pane` sends `SIGHUP` to the pane's foreground process group only. An agent's background children, such as a dev server it started, can survive. Slice 3 sends signals to the process group of `#{pane_pid}` first, read again from `tmux` and checked against the tag, then kills the pane. It never signals a process ID taken from the coordinator's record alone, because a same-user caller can forge `ObserveSwarm`.

### 2.6 Telling an idle lead

A briefing reaches a session at its next hook. An idle lead has no next hook until the owner types. ADR 0048 pushes a message into an open Claude Code session through a channel the host documents (`WAKE_HOSTS` in `crates/langspan-core/src/wake.rs`), and only for sessions with that MCP channel on.

**Decision for slice 3.** Use the wake path where it is set up, and otherwise leave the notice for the next hook and flag the lead's lane in the control pane ("2 notices waiting"). Typing a fixed line into an idle pane with `tmux send-keys` would reach every host, but it is a new delivery path that ADR 0048 rules out ("Only a host that documents one qualifies"). That needs an ADR change (owner question d).

### 2.7 Threat model additions

Add to [the threat model's "Starting a swarm"](../security/threat-model.md#starting-a-swarm):
- Spoofing: `SwarmAdd` and `SwarmEnd` check the lead cooperatively. A forged add can at most open one pane up to the cap, of a host already offered, with the owner's own settings, in a pane the owner sees.
- Tampering: the rebind path accepts a new session only for the pane recorded for that member.
- Denial of service: at most 16 members over a run; an add request expires after 30 s; the pane watcher's call is bounded.
- Elevation of privilege: Stop signals only process groups read again from `tmux` panes carrying the swarm's tag.

### 2.8 Protocol and schema

- No protocol version bump. The `swarms` capability grows: `SwarmAdd`, `SwarmEnd`, the `Opened` and `Unstarted` steps, `SwarmAttach`'s two optional fields and the `SwarmMemberRebound` and `SwarmEnded` events. A capability's meaning can grow before its first release; `swarms` has not been released.
- New fields are `#[serde(default)]` so events slice 2 wrote still replay. `SwarmReservation` has `deny_unknown_fields`, so an earlier build stops on the new events, as the compatibility policy says.
- Each new `Command` gets a vector in `tests/quick/command_vectors.rs`, a case in `crates/langspan-core/tests/decision_golden.rs` with golden decisions in `crates/langspan-core/tests/golden/decisions/swarm.golden`, and `authority` classes. The frozen decision check admits the new commands and keeps the old ones' decisions exactly ([engineering practice](../engineering.md)).

## 3. Pull requests, WIP limits and parallelism

Slice 2 must have merged P6 to P8 before Q3 to Q6. At most 5 pull requests are open, one of them the debt slot.

| PR | Contents | Hot component | Depends on | Runs in parallel with |
| --- | --- | --- | --- | --- |
| Q1 docs | Threat-model rows (2.7); usage page section "Add agents, leave and come back", marked unavailable; this plan | none | – | everything |
| Q2 core lifecycle | `SwarmAdd`, `Requested` and `Unstarted`, the 16-member cap, `SwarmEnd` and the `Ended` state, `live_in` change, exit reasons, `SwarmTmux` and `Opened`, the ledger release on exit, `notices`, vectors, goldens and properties | protocol | slice 2 P2, P5 | Q1, Q3 |
| Q3 rebind | `SwarmAttach{member, pane_id}`, `SwarmMemberRebound`, task move, `src/hook/swarm.rs` reading `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE`, a real Claude `/clear` capture | protocol, hook | Q2 | Q4 |
| Q4 launcher | `src/swarm.rs`: `Opened`, `LANGSPAN_SWARM_MEMBER`, opening requested panes, the pane watcher, process-group stop, `reattach`, server-gone reconciliation; `tests/swarm_launch.rs` | none | Q2, slice 2 P6 | Q3, Q5 |
| Q5 CLI | `swarm add`, `swarm end`, `swarm attach`, `swarm stop SWARM`; help, `flags.rs`, `option_table`, goldens, transcripts | cli | Q2, Q4 | Q3 |
| Q6 interface | front door "Return to swarm" row, End key with confirmation, outside participants, notices count on the lead's lane, "Run ended" state, layout fallback; `src/cli/live/tests.rs` cases | cli | Q5, slice 2 P8 and P9 | – |
| Q7 briefing | `render.rs` notices for the lead, golden `tests/golden/briefing/swarm-lead-notices.txt` | briefing | Q2 | Q4 to Q6 |
| Q8 evidence | `docs/evidence/swarm-detach/`, `IMPLEMENTATION_STATUS.md` row | none | Q6, Q7 | – |

Waves:
1. Q1, Q2.
2. Q3, Q4, Q7.
3. Q5.
4. Q6.
5. Q8.

## 4. Test scenarios per unit (real things)

**Q2 and Q3, core** (`crates/langspan-core/tests/core/swarms.rs`, `task_ledger.rs`, `replay.rs`, `decision_golden.rs`, `properties.rs`):
- The lead adds a member: `Requested`, then `Started`, then `Joined`. A member's add is refused with `not_swarm_lead`; a hand-started session's add with `not_swarm_member`.
- Cap: with four live members a fifth add is refused; after one exits, the add succeeds. The seventeenth member over a run is refused.
- A request older than 30 s reads as `Unstarted` in the view and appears once in the lead's notices.
- Exit releases claimed and blocked tasks to `open` with the fixed reason; a verified task stays verified.
- End: refused for the lead while a task is claimed; accepted for the owner's command; the core ends the run when the last member exits. After End, add, ledger changes and waiting reports are refused; exits and Stop are accepted.
- A second swarm can start in the workspace after the first ended, and not while it runs.
- Rebind: same pane, new session gives `Rebound` and moves its tasks; another pane is refused; a gone member is refused.
- Property test: random sequences of add, attach, exit, rebind, end and stop never give more than four live members, never two members bound to one session, and never a task owned by a session that is not a joined member, except in an ended or stopped swarm.
- Replay of each sequence equals the decided state.
- Mutation checks: drop the exit release, or let a member add, and a named test fails.

**Q4, launcher** (`tests/swarm_launch.rs`, real `tmux`, a real daemon, a temporary repository, the fake `claude` from slice 2's P6 tests):
- `swarm add` from the lead's pane opens a third pane within 5 s, tagged, with `LANGSPAN_SWARM_MEMBER=claude-3` in its environment (`printenv` into a file).
- With the control pane killed, `swarm add` is refused at once with the reattach message, and no pane opens.
- `kill-pane` on a member's pane gives `Exited{pane_closed}` within 5 s; the fake `claude` exiting gives the same with the pane still present and dead.
- Stop: the fake `claude` starts a background `sleep` in its process group; after Stop, neither process exists. An untagged pane and its process are untouched.
- Detach: start privately, detach the client (`tmux detach-client`), and the fake agents keep writing a heartbeat file; `langspan swarm attach` (run under `script` to give it a terminal) attaches to the same session.
- Enclosing: start inside an "owner" server with sentinel bindings; `swarm attach` selects the window; `list-keys`, `show-options -g` and `show-options -s` are byte-identical before and after.
- Server gone: `kill-server`, then `swarm attach` reports `server_gone` and the run ends; a `tmux` call that times out changes no state.

**Q5 and Q6, interface:** `option_table` rows, `cli_golden` and `cli_transcript` cases for each new outcome; `src/cli/live/tests.rs` for the reattach row's default selection, outside participants with 0 and 6 hand-started sessions, the End confirmation, the "Run ended" lanes at 40 columns and in monochrome, and `LANGSPAN_NO_ANIMATION`.

**Q7, briefing:** goldens for each notice; notice text never contains a task title or a summary from an agent (feed one holding an instruction and assert its bytes are absent).

**Acceptance evidence required by the ADR for slice 3** (Q8, `docs/evidence/swarm-detach/`):
- Detach and reattach with the swarm still working, inside and outside the owner's `tmux`, with `diff` of the owner's options, keys and configuration file before and after.
- A real Claude Code lead adding a member through `langspan swarm add`, the pane opening, the brief received, and the member closing its pane, with the lead's next briefing naming the exit. The coordinator's event log shows the sequence.
- A full swarm: the lead's fifth add refused, with the message it saw.
- A run ended by the lead with panes left for review, then Stop, with `ps` before and after showing no agent process left.

## 5. Owner questions

- **(a) A member's tasks when it leaves.** Recommended: release its claimed and blocked tasks to `open` with a fixed reason, so the lead reassigns them. The alternative keeps them claimed until the lead reopens each one.
- **(b) Layout with five panes.** Recommended: keep the control pane on top at 30% with agents side by side, and fall back to `tiled` under 120 columns; revisit after the recording.
- **(c) A lead that leaves.** Recommended: flag it to the owner and let the owner end or stop the run; no automatic new lead in slice 3. Alternative: the owner names a member as the new lead from the control pane.
- **(d) Pushing notices into idle panes with `tmux send-keys`.** Recommended: not in slice 3. Propose it as an amendment to ADR 0048 with fixed text, only into a pane whose member is `Idle`, never into the pane the owner has focused, and measure it in slice 4 where other hosts have no wake path.
- **(e) Ended runs and new swarms.** Recommended: an ended run stops blocking a new swarm in its workspace, and its panes stay until the owner stops it. Alternative: a new start refuses until the old panes are closed.

## 6. Decided in this plan

- The control pane's process opens every pane after the start; the lead only records a request. The coordinator still spawns nothing.
- `MAX_SWARM` counts live members; a run has at most 16 members over its life.
- Every leave, from any signal, is one `SwarmMemberExited` event with a reason.
- Rejoin is by pane, through `LANGSPAN_SWARM_MEMBER` and `TMUX_PANE`; slice 4 reuses it for hosts without a caller-chosen session ID.
- Reattach `exec`s `tmux attach` only on LangSpan's private server; on the owner's server it selects the window or prints the owner's command.
- End and Stop are different states; Stop signals process groups read again from tagged panes.

### Critical files for implementation

- `crates/langspan-core/src/swarm.rs` (`reserve`, `next`, `live_in`, `session_exit`, `brief`, `views`, `SwarmMember::wait`)
- `crates/langspan-core/src/ledger.rs` (`membership`, `LedgerTask::change`)
- `src/hook/swarm.rs` (`attach`, `SWARM_ENV`) and `src/hook/lifecycle.rs` (the `attach` call at session start)
- `src/tmux.rs` (`split_pane`, `apply_swarm_layout`, `pane_swarm_tag`, `kill_swarm_pane`, `select_window`, `kill_server`, `private_socket_name`, `session_name`)
- `src/swarm.rs` and `src/cli/swarm.rs` (slice 2 P6 and P7)
