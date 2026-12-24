# Start a swarm

**For:** developers who want to start several coding agents together on one
task in a shared checkout.
**Covers:** starting Claude Code and Codex in `tmux` panes,
the control pane, the task ledger and stopping a swarm.
Antigravity and Grok Build can also start as a lead or member. Native swarm acceptance is pending.

A **swarm** is the group of agents you start together on one task. You pick one
**lead** and up to three other agents (4 members at most). LangSpan opens each
agent's interactive **harness** in its own `tmux` pane, registers and briefs
every session before its first turn, and coordinates their edits, messages and
task ledger while the lead plans and delegates the work. Sessions you start by
hand stay coordinated as before.

## Requirements

- **Platform:** macOS, Linux or WSL. Native Windows refuses to start a swarm
  ([ADR 0055](../adr/0055-windows.md)).
- **`tmux`:** version 3.2 or later. Setup and `langspan doctor` check for
  `tmux` and print the install command for your platform if it is missing.
- **Agents:** Install each host you choose and its LangSpan hooks for the
  workspace. For Codex, enable `features.hooks`. The launcher asks Codex
  which hooks are active and trusted before opening panes.
  For Antigravity, install `agy` and enable the workspace hooks in
  `.agents/hooks.json`. For Grok Build, install `grok`, start it once, then
  run `langspan install --hosts claude-code --apply`. That writes the native
  Grok hooks to `~/.grok/hooks/langspan.json` (or under `GROK_HOME`). The
  launcher checks that file for this coordinator's session-start hook before
  opening panes and names the install command when it is missing.

- **Signed in:** each tool is asked with its own status command (`claude auth
  status`, `codex login status`, `agy models`, `grok models`). LangSpan reads
  no credential. A tool that gives no clear answer is not reported as signed
  out. Codex with another `model_provider` in its `config.toml`, or in the
  profile it uses, isn't asked, because its status command only knows OpenAI's
  sign-in. A tool that says it is signed out still starts, with a warning: it
  can be wrong.

`langspan swarm start` checks all of this before it opens anything. On a
terminal it offers to put right what is missing, one question for each tool,
or to start without that tool. For Codex hooks that wait for your approval it
shows each hook first. Without a terminal it lists what is missing with the
command for each, and starts nothing. `langspan swarm check` prints the same
list as JSON. Setup writes the skill `langspan-start` for every tool: say
"start a swarm on" and your goal where you are, and it does all of this for you.

## Start from your checkout

Run `langspan swarm start` in your checkout and name each agent's tool. With
`--goal`, the lead starts on the task. Without it, give the task to the lead
in its pane.

```sh
langspan swarm start --lead claude-code --with claude-code --goal "Fix the failing parser tests"
langspan swarm start --lead codex --with claude-code,codex
# Trunk only (unreleased), pending native acceptance as of 6 December 2026
langspan swarm start --lead antigravity --with claude-code
# Unreleased, no live Grok swarm run yet as of 13 December 2026
langspan swarm start --lead claude-code --with grok
```

### Grok Build members

LangSpan records
Grok sessions as Claude Code ([ADR 0066](../adr/0066-grok-build-native-hooks.md),
issue #1201), so the roster and control pane show a Grok member as a Claude
Code session named `grok-N`. Each Grok pane starts `grok` with no arguments
at the checkout, with `GROK_HOME` set to the Grok home the launcher checked.
Grok picks its own session ID, so its first session-start hook joins the
member named in its pane in the same way as a rejoin. The native Grok hook
does not step aside for a project-level Claude Code hook, because Grok skips
LangSpan's imported Claude hooks.

What is verified: unit tests cover the launch command, the pane's
`GROK_HOME`, the hook-file check (every event Grok supports must reach this
coordinator, with the tool matcher this version writes). A test runs the real native hook command in a checkout with a
project Claude hook and a recorded pane, and the member joins and gets its
brief. Known gap: messages sent to a Grok member's reserved session ID are
not routed, and the lead gets no "joined as" notice when the member binds its
own session ID. Reserved-ID routing covers Antigravity sessions only, and Grok
sessions are recorded as Claude Code. Address a Grok member by the session ID
the roster shows once it joins. Not yet verified: a live Grok swarm run, that
Grok passes the pane's `LANGSPAN_SWARM`, `LANGSPAN_SWARM_MEMBER` and
`TMUX_PANE` variables to its hooks, and the brief reaching Grok's first turn.
Waiting flags for Grok panes are also unverified: Claude Code's extra waiting
hooks come from `--settings`, which `grok` does not take.

The launcher uses the workspace of the offered hosts' project hooks
that run in this checkout. In a linked worktree, the inherited hook resolves
the worktree's own workspace. If several hosts apply, their workspace IDs and
roots must agree. A conflict names both registrations before any pane opens.

One live swarm is allowed per workspace. Starting a second swarm in the same
workspace refuses and names `langspan swarm stop`. Starting a swarm from inside
an existing swarm (`LANGSPAN_SWARM` set) is also refused.

### How `tmux` runs

- **Outside `tmux`:** LangSpan starts a private `tmux` server with `-L` and
  `-f /dev/null`, so it never reads or changes your `~/.tmux.conf` or
  `~/.config/tmux/tmux.conf`.
- **Inside your `tmux`:** LangSpan opens the swarm as one new window in your
  current session without setting global options, key bindings or sourcing
  files.

At 120 columns or wider, the control pane appears at the top with the
agent panes side by side below it. Narrower windows use the tiled layout.
Give the lead your task in the lead's pane.

### The lead's tools

When you supply a goal, the lead can edit tracked files and send independent
parts to workers. Normal file admission and host permissions apply. Workers
receive their first prompt at startup and use `"$LANGSPAN_SWARM_CLI" brief SESSION --wait`
to wait for a directed message from the lead. The launcher supplies its own
executable's absolute path so the command works across CLI versions on `PATH`.

When you start without a goal, the lead has the following delegation settings.

- **Claude Code:** the lead starts with `--tools Bash,Glob,Grep,Read` and a
  `--disallowedTools` list that includes `Agent`, `Task`, `Edit`, `Write` and
  `NotebookEdit`. Its built-in tools are limited to Bash, Glob, Grep and Read.
  The shell stays for `langspan` commands. Your Claude Code permissions decide
  any other command it runs. The mechanism is verified in Claude Code's print
  mode only, and its effect on MCP tools is unverified.
- **Codex, Antigravity and Grok Build:** LangSpan can't remove the lead's edit and shell
  tools. The start says so and names the refusal below, the only enforcement
  for these leads.

Other members keep their host's usual tools.

In this goal-free mode, LangSpan's hooks also refuse the lead's edit of a file the
repository keeps: a tracked file, or a new file Git doesn't ignore. A shell
command that names the file it writes is refused the same way. The refusal
names the workers to hand the task to, an idle one first, with the
`langspan message` and `langspan task add` commands to use. With no worker
in the swarm, it gives the `langspan swarm add` command instead. If the run
has used all 16 members, the edit goes ahead so the lead isn't stuck. Files Git
ignores, such as the lead's notes, stay the lead's to write. Only a pane the
swarm started is checked, and a shell command that doesn't name its files can
still change them.

## Registration, the brief and waiting on you

Each agent pane waits for the coordinator to record its pane ID and process ID.
If the launcher is interrupted, the waiting process cancels startup within 15
seconds and prints the reason in its pane. Run `langspan swarm stop` before
starting again.

Before the first turn, the installed hook registers the member's session and
gives every member the same fixed brief: who is in the swarm, who leads, the
cap of 4, and how to use `langspan message`, `handoff` and `langspan task`.
Nothing from a repository or another agent enters the brief.

Members share one checkout and build cache and allow about one heavy build
per three cores. They pause new workers if load exceeds the core count or
the coordinator slows. At the end of a task they capture verified lessons
in a check, test, type, issue or guide, with dated evidence, or say why
nothing merits keeping.

Each agent runs under its host's permission settings. Joining a swarm grants
no permission to commit. When any pane
waits on you (a permission prompt, a question, a pane that has not joined yet
or an idle prompt), the control pane and the window's title name it.
While a member has not joined, LangSpan says so and never that no agent is
waiting on you: that member may stand at a question LangSpan can't see. To
hear of it where you are, run `langspan swarm view --wait`: it ends when an
agent needs you or leaves, or when no agent can go on by itself, and prints the
command that goes there and the one that waits for the next need. It says why
an agent's reply failed, such as a usage limit. Antigravity reports no end of
a reply, so an Antigravity agent counts as idle after two minutes without a
sign of it, unless a tool call is open. Ten silent minutes of an open call, or
of any other agent, are told as such: it may have stopped, or run one long
command. The
start skill runs `--wait` in the background where the tool can, and tells you
in the conversation. `langspan swarm attach` focuses that agent's pane;
answer it there. To go to
another member, add `--member NAME`. In the private server, Ctrl-b and an arrow
key move between panes. To write to a member, run
`langspan swarm message TEXT --to NAME`; without `--to`, every member that has
joined gets it, and no session outside the swarm does.
`langspan swarm view --member NAME` shows one member's state, session ID and
workspace ID, and what holds it up.

## Task ledger

Swarm members track work through the coordinator's **task ledger** (up to 64
tasks per swarm):

```sh
langspan task add "Check the parser" --session SESSION --request-id add-parser
langspan task list --session SESSION
```

A member can claim an open task, mark a claimed task `blocked` (with a reason)
or `verified` (with evidence), or release it back to `open`. Only the lead can
mark a `verified` task `done` or reopen a task. See the
[task commands](../reference/cli.md#swarms-and-their-tasks) for each transition.

## Add a member

This command is in development and is unavailable in version 0.52.0.

From the joined lead's pane, use the lead's session ID from its brief to
request a Claude Code member. Use a new request ID for each member. To retry
the same request, repeat the command with the same ID.

```sh
langspan swarm add --session SESSION --host claude-code --request-id add-reviewer
```

Keep the control pane open. It opens the new pane in the swarm's window
and the member joins through its session-start hook. A request that stays
unopened for 30 seconds becomes `unstarted`.

The lead counts toward the limit of four live members. Requested, reserved,
started and joined members each occupy one slot. An exited or unstarted
member frees its slot. The initial roster and every accepted addition count
toward the limit of 16 members over the run.

## Restart a member

Closing a member's pane returns its claimed and blocked tasks to the open
list. The same happens when its process exits and tmux keeps the pane for
review. Keep the control pane running so it can observe either change.
If the lead leaves, the control pane says so.

The lead's next briefing reports closed panes, requests that did not open
and waits for held edits that expired. A notice that does not fit waits
for a later briefing.

Run `/clear` in the member's Claude Code pane, or resume there after a crash.
The first session-start hook in the same workspace rejoins with the member's
name and role. Its tasks keep their status, reason and evidence. Use the new
session ID from the brief for task commands. LangSpan refuses the replaced
session's write admissions and task claims.

## Return to a swarm

Close the outer terminal to detach. From the same checkout, run `langspan swarm attach` to return.
Add the swarm ID to check that you are returning to the run you intended.

The agents keep their panes and tasks across a detach or coordinator restart.
For a private server, your terminal joins the recorded session. In the owner's
tmux, LangSpan selects the recorded window. From another server or outside
tmux, it prints the socket and command to reach the owner's session.

If tmux confirms the session is gone, LangSpan records the member exits and
ends that swarm with reason `server_gone`. If inspection fails, retry after
tmux responds. An older swarm without a recorded location can be reached
through its original tmux session.

## End a run for review (unreleased)

From the joined lead's pane, run `langspan swarm end --session LEAD --request-id ID`.
Add `--summary TEXT` to leave a labeled note of up to 400 bytes in the run view.
Finish or release claimed and blocked tasks first. Retry the same request with the same ID and arguments.

As the owner, run `langspan swarm end` from your own terminal to end the run, even with tasks outstanding.
It asks once; without a terminal it needs `--yes`. LangSpan refuses an agent's session.
The panes stay open for review. The control pane shows who ended the run and records later exits.
If every member leaves, the run ends automatically. You can start another swarm in the workspace
and return to the earlier panes with `langspan swarm attach SWARM`.

## Stop the swarm

To stop a running swarm and end its agent panes, run this from your own
terminal in the same checkout:

```sh
langspan swarm stop
```

It asks first; `--yes` skips the question. Without a terminal it stops at once.

To close a specific running or ended run in this checkout, use `langspan swarm stop SWARM` (unreleased).
LangSpan refuses a member pane or a caller identified as an agent session.
If the control pane is opening a pane at that moment, Stop waits up to five seconds for it to finish.
If it is still busy then, Stop changes nothing and names the role and process ID of the process holding the pane lock, and how long it has held it.
Stop sends `SIGTERM` to each verified agent process group, including background children in that group.
After five seconds it checks each surviving group again and sends `SIGKILL` if the pane still owns the group.
It then closes the verified panes. Stop reports panes left open when the launch record, current pane process, or tag does not match.
On Linux, Stop also closes a verified dead pane if it can confirm that the group contains only zombies (exited processes waiting to be reaped).
If an older run has no launch record for a pane, review and close that pane yourself.

## Headless swarms

A headless swarm lets live headless sessions share the task ledger without `tmux` or interactive panes. It enforces the same limits as a `tmux` swarm (4 live members, 16 members over the run, one live swarm per workspace).

### Registering headless workers by host

Every member of a headless swarm must be registered as a live headless session before starting or joining.

| Host | Automatic detection | How worker loops register as headless |
| --- | --- | --- |
| Claude Code | Yes, when Claude Code sets `CLAUDE_CODE_SESSION_ATTENDED=0` (for example under `claude -p`). | Automatic under `claude -p`, or call `langspan session start ID WORKSPACE --headless --request-id ID`. |
| Codex | None (`codex exec` hooks match interactive sessions). | Call `langspan session start ID WORKSPACE --headless --request-id ID`. |
| Antigravity | None. | Call `langspan session start ID WORKSPACE --headless --request-id ID`. |
| Grok Build | None (runs through the Claude Code hook adapter). | Call `langspan session start ID WORKSPACE --headless --request-id ID`. |
| Custom loop without hooks | None. | Call `langspan session start ID WORKSPACE --headless --request-id ID`. |

### Start, join, track tasks and shut down

Both `swarm start --headless` and `swarm join` derive the workspace from the registered session, so they do not require `tmux` or a project hook in the current directory:

```sh
langspan session start codex.lead w --headless --request-id reg-lead
langspan session start codex.w1 w --headless --request-id reg-w1
langspan swarm start --headless --lead codex.lead --request-id start-1
langspan swarm join --session codex.w1 --request-id join-1
langspan task add "Check the parser" --session codex.lead --request-id add-1
langspan task claim t1 --session codex.w1 --request-id claim-1
langspan task verify t1 --evidence "unit tests passed" --session codex.w1 --request-id verify-1
langspan task done t1 --session codex.lead --request-id done-1
langspan swarm end --session codex.lead --summary "Parser checked" --request-id end-1
```

- **Retries:** Repeat `swarm start --headless --lead SESSION` with the same `--request-id` to replay the created swarm. Omitting `--request-id` also returns the running headless swarm while that lead is active. Repeat `swarm join --session SESSION --request-id ID` with the same ID to replay, or with a new ID while already joined to read the current roster without adding a duplicate member. Reusing a `--request-id` for a different session returns `request_id_conflict`.
- **Refusals:** `swarm start --headless` refuses `--with` (workers join explicitly), unknown or interactive sessions, and a workspace that already has a live swarm. `swarm join` refuses interactive sessions, ended sessions, sessions in another workspace without a live headless swarm, and joins past the four-live / sixteen-total member cap.
- **Shutdown:** The lead ends a headless swarm with `langspan swarm end --session LEAD [--summary TEXT] --request-id ID` (without needing `LANGSPAN_SWARM`). The owner can stop a headless swarm without `tmux` using `langspan swarm stop [SWARM]`. Ending a worker's session returns its claimed and blocked tasks to `open`, and ending the last live member ends the run automatically.

## Related documents

- [ADR 0063: Start a swarm of agents from LangSpan](../adr/0063-start-a-crew-from-langspan.md)
- [Plan: ADR 0063 slice 2](../plans/0063-slice-2-swarm-start.md)
- [Threat model: Starting a swarm](../security/threat-model.md#starting-a-swarm)
- [Keyboard recordings and pane output from Claude Code](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/swarm-claude-code/README.md)
- [Roadmap issue #1146](https://github.com/Langspan/LangSpan.dev/issues/1146)
