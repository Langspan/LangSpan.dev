# Command reference

**For:** anyone who needs the exact name and purpose of a `langspan`
command.
**Covers:** every command, grouped by task, with the global options, the
environment variables, the output streams and the exit codes.
**Before you start:** `langspan --help` prints the full usage of every
command. This page summarizes it and links the guide that has the options and
examples.

`tests/tool_count_in_docs.rs` fails when a command in the parser's command
table has no row here, so this list stays complete.

## Global options and conventions

```text
langspan [--state-dir DIR] COMMAND [--json]
```

| Option or rule | Meaning |
| --- | --- |
| `--state-dir DIR` | The coordinator's state directory. Every hook, CLI call and MCP client that coordinates one checkout must use the same one. |
| `--json` | Print the complete response as JSON on stdout, including `replayed`, `generation` and `lease_valid`. |
| `--request-id ID` | Required by every command that changes state, except `swarm start`, `swarm attach`, `swarm message` and `swarm stop`, which supply their own. To retry after an unknown outcome, repeat the same ID and command; a new operation needs a new ID. |
| Dry runs | Commands that write files outside the state directory, such as `install`, `uninstall`, `land` and `refactor`, show the change and write it only with `--apply`. |

## Environment variables

| Variable | Effect |
| --- | --- |
| `LANGSPAN_STATE_DIR` | The state directory when `--state-dir` isn't given. |
| `XDG_STATE_HOME` | The state directory is `$XDG_STATE_HOME/langspan` when neither of the above is set; otherwise `~/.local/state/langspan`. |
| `LANGSPAN_AUTOSTART` | `off` stops a hook or `langspan mcp` from starting a coordinator when it finds none. |
| `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `HERMES_HOME` | Where `install` and `doctor` find Claude Code's, Codex's and the Hermes agent's configuration. `--home DIR` ignores them. |

The state directory can hold an owner-only `config.json`; see
[configuration and limits](../usage/configuration-and-limits.md).

## Output and exit codes

stdout carries the result, or JSON with `--json`. Logs go to stderr.

| Exit code | Meaning |
| --- | --- |
| 0 | Success. |
| 1 | An error, coordination unavailable, or a failed check. |
| 2 | A conflict, a refused push, or a target that kept moving. |
| 3 | An inactive historical grant. For `commit --mine`: committed, with some of the session's hunks left out. |
| 4 | Stale source: a file changed since the session read it. |
| 5 | An inconclusive check. |
| 6 | Not ready to land: no current passing check. |
| 7 | The landing didn't get the push turn; nothing was done. Also a held landing while the line is stopped. |
| 8 | Pushed, but the landing wasn't recorded. |
| 9 | Whether a push happened isn't known; read the output. |

The [error codes](../usage.md#error-codes) name each refusal a command can
return.

## Swarms and their tasks

Run swarm commands from the workspace. Each task command takes the joined
agent's `--session SESSION`. Task changes also take `--request-id ID`.
A successful task command exits 0. A refused change exits 1 and gives the reason.
See the [swarm guide](../usage/start-a-swarm.md) for the release status.

| Command | What it does |
| --- | --- |
| `langspan swarm start --lead HOST [--with HOST,...] [--goal TEXT]` | Starts a lead and up to three other agents in tmux. Choose `claude-code`, `codex`, `antigravity` or `grok` independently for each pane. A goal starts the lead's turn and prompts its workers to receive assignments. With `--json`, prints the pane details and leaves the swarm running. |
| `langspan swarm start --headless --lead SESSION [--request-id ID]` | Starts a headless swarm for a live headless session in its registered workspace, without tmux. Retries safely with the same `--request-id` or without one while that lead is running. |
| `langspan swarm join --session SESSION --request-id ID` | Joins a live headless session to the running headless swarm in its registered workspace. |
| `langspan swarm attach [SWARM] [--member NAME]` | Returns to the running swarm in this checkout, at the named member, else at the agent waiting for you when there is one. An agent can't run it. |
| `langspan swarm message TEXT [SWARM] [--to NAME]` | Sends TEXT to every member that has joined, or to one member or other session in this workspace, named by member name or session ID. Each reads it at its next step. From an agent's shell, that agent is the sender. |
| `langspan swarm end [SWARM] [--yes]` | Ends the run as its owner and keeps the panes for review. Asks once; without a terminal it needs `--yes`. Agents are refused. |
| `langspan swarm end --session LEAD [--summary TEXT] --request-id ID` | Ends the run (keeps tmux panes open for review; works without `LANGSPAN_SWARM` for headless swarms). |
| `langspan swarm add --session SESSION --host claude-code --request-id ID` | Requests another Claude Code pane from the joined lead. The control pane must be open. |
| `langspan swarm stop [SWARM] [--yes]` | Stops the running swarm in this workspace (headless swarms stop without tmux). In a terminal it asks first, and `--yes` skips the question; without a terminal it stops at once. Give the ID to stop a running or ended swarm. Reports panes left open. |
| `langspan swarm view [SWARM] [--follow \| --member NAME]` | Prints who works, who waits for you, and task progress. It also names what holds others up: refused edits, files to reread, held commits and waiting landings. `--follow` keeps it current until you stop it. `--member` shows one member with its session and workspace IDs. |
| `langspan task add TITLE` | Adds an open task and returns its ID. Quote a title that contains spaces. |
| `langspan task claim TASK` | Claims an open task or resumes a blocked one. |
| `langspan task block TASK --reason TEXT` | Records what blocks a claimed task. |
| `langspan task verify TASK --evidence TEXT` | Records the evidence for a claimed task. |
| `langspan task release TASK` | Gives a claimed or blocked task back to the pool and clears its owner. The owner or the lead can do this. |
| `langspan task done TASK` | Marks a verified task done. Only the lead can do this. |
| `langspan task reopen TASK` | Returns the task to open and clears its owner. Only the lead can do this. |
| `langspan task list [--after TASK]` | Lists up to 16 tasks with their owners, reasons and evidence. Use the returned cursor for the next page. |

## Set up and connect

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan setup --interactive` | Prints that `langspan setup` shows its plan and asks once. | [Run setup](../usage/set-up-in-one-command.md#run-setup) |
| `langspan setup` | Shows one plan (hosts, files, login service, state directory), asks once, applies it, starts the coordinator and runs `doctor`. `langspan setup repository` sets up landing alone: it shows the remote's default branch and any landing policy, and can create `.langspan/land.json`. Without a terminal it takes `--remote`, `--onto`, `--check` and `--quarantine`, prints the plan and writes it with `--yes`. Landing on the remote's default branch is asked about separately, and with `--yes` needs `--release-branch`. | [Set up in one command](../usage/set-up-in-one-command.md) |
| `langspan install` | Installs the hooks and the MCP server in each host's user configuration. Dry run unless `--apply`; `--skill` adds the skill. | [Connect a native agent](../usage/connect-a-native-agent.md) |
| `langspan uninstall` | Removes only what `install` and `setup` wrote, and stops the coordinator. `--purge` also deletes the state directory. | [Quickstart](../quickstart.md#remove-langspan) |
| `langspan hosts` | Lists each agent host, whether its configuration exists, and its install state. Reads only. | [Connect a native agent](../usage/connect-a-native-agent.md) |
| `langspan doctor` | Says what is and isn't working, each line `ok` or `FIX` with the fix, including working copies lacking lines `HEAD` gained with no live owner. `langspan doctor restore` previews or (with `--apply`) saves those leftover edits under the state directory and reverses the saved patch in the working tree. Staged changes stay in the index. | [Troubleshooting](../troubleshooting.md) |
| `langspan hooks install HOST` | Installs one project's hooks in that checkout. | [One project](../usage/connect-a-native-agent.md#one-project) |
| `langspan hooks remove HOST` | Removes one project's hooks. | [One project](../usage/connect-a-native-agent.md#one-project) |
| `langspan hook HOST` | The hook a host runs for each event. Not for people to run. | [How LangSpan works](../concepts/how-langspan-works.md) |
| `langspan guidance` | Prints LangSpan's block for `AGENTS.md` or a Cursor rule. `langspan guidance install` writes it into a file and `langspan guidance remove` takes it out. | [A LangSpan block in AGENTS.md](../usage/connect-a-native-agent.md#a-langspan-block-in-the-repositorys-agentsmd) |
| `langspan git-hook install` | Installs a Git `pre-commit` hook that holds, once, a commit made in a terminal or editor that takes a live session's lines. `langspan git-hook run` is what the hook calls. | [Hold a commit made outside an agent shell](../usage/commits-in-a-shared-checkout.md#hold-a-commit-made-outside-an-agent-shell) |
| `langspan statusline` | Working sessions, requests for input, prevented conflicts and failed checks in this repository. Set the character budget with `--width N`. | [A status line in Claude Code](../usage/connect-a-native-agent.md#a-status-line-in-claude-code) |
| `langspan notify on` | Turns desktop notices on or off, or shows their state. | [Desktop notices](../usage/desktop-notices.md) |
| `langspan daemon` | Runs the coordinator in the foreground. | [Start the coordinator](../usage/start-the-coordinator.md) |
| `langspan mcp` | Serves MCP over stdin and stdout. | [MCP tools](../usage/mcp.md) |
| `langspan demo` | Shows a real refusal with no agent, then removes everything it made. | [Quickstart](../quickstart.md) |

## Workspaces and sessions

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan watch --ndjson` | Emit a snapshot and one line per new persisted event. Scope the summary with `--root DIR`. Stop after `--max-lines N` lines. | [Follow state changes](../usage/the-day-so-far.md#follow-state-changes) |
| `langspan status` | Workspaces, sessions, intents and open holds. `langspan status --json` includes a top-level `summary` across all workspaces. `--mine` lists this session's uncommitted lines; `--all` reads every record. | [Commits in a shared checkout](../usage/commits-in-a-shared-checkout.md) |
| `langspan workspace add ID ROOT` | Registers a workspace. A session's first hook does this for you. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan workspace list` | Every workspace, its root, sessions, notes and messages. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan workspace move ID NEW_ROOT` | Rebinds a workspace to a checkout you moved, keeping its history. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan workspace remove ID` | Takes a workspace out of status, briefings and the dashboard. Dry run unless `--apply`. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan session start ID WORKSPACE [--headless]` | Registers or reattaches a session. `--headless` marks it headless for headless swarms and handoffs. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan session attach-pid SESSION PID` | Observes a session's process (Linux, macOS). | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan session end ID --request-id KEY` | Ends an idle session and records who ended it. Recent activity, a live lease or a bound process without a verified exit prevents ending. | [Line ownership](../adr/0028-line-ownership.md) |
| `langspan adopt SESSION` | Takes over an ended session's uncommitted lines as this session's. | [Take over an ended session's work](../usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work) |

## WCP commands

`langspan wcp [--state-dir DIR]` reads JSON-RPC discovery and operation requests on stdin and writes one reply per request on stdout. Start the coordinator first. See the [handshake and capabilities](../wcp.md#conformance).

Each command accepts `--json`.

| Command | What it does |
| --- | --- |
| `langspan session list` | Lists session IDs, workspaces, harnesses, generations and live lease counts. |
| `langspan session show ID` | Adds the intent summary and each live lease's ID, paths and expiry. |
| `langspan claim PATH... --session ID --request-id KEY [--ttl-ms N]` | Alias for `admit`, with the same 5000 ms default. A conflict or a request for `--shared` exits 2. |
| `langspan release PATH... --session ID` | Completes each live lease held by that session that covers a named path. Reports any additional paths released. |
| `langspan handoff SESSION TEXT [PATH...] --request-id KEY` | Leaves a handoff for the next other session. |
| `langspan gate status [OID] [--root DIR]` | Reads recorded checks for the commit's tree. The revision defaults to HEAD and the directory defaults to the current directory. |

The gate verdict is `fail` if any receipt failed, `pass` if at least one passed and none failed, and `none` otherwise.
Door classifications (`ONE-WAY` and `TWO-WAY`), the `hold` verdict and `gate run` are planned.

## Coordinate edits

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan admit SESSION PATH...` | Requests a hold on a set of files. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan complete SESSION LEASE` | Completes an admission and ends its hold. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan check-write SESSION PATH...` | Checks a write before making it, on a host without hooks. | [Check before a write](../usage/look-up-symbols-and-affected-files.md#check-before-a-write-on-a-host-without-hooks) |
| `langspan intent set SESSION PATH...` | Declares work, optionally with a kind such as `rename` and the symbol. `langspan intent end` ends it. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |
| `langspan brief SESSION` | Shows the peer work a session would be told about. In a worker pane, `--wait` waits up to 30 seconds for a directed message from the lead. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |
| `langspan reserve SESSION KEY` | Takes the next number of a key, such as `adr`, for this repository. | [Configuration and limits](../usage/configuration-and-limits.md) |
| `langspan policy WORKSPACE` | Shows the coordination policies; `policy set` makes a held edit wait or refuse. | [Coordination policies](../usage/coordination-policies.md) |

## Commit, check and land

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan commit --mine -m MESSAGE [-m MESSAGE]...` | Commits only this session's lines. Repeat `-m` or `--message` for each paragraph, in order. | [Commit your own lines](../concepts/commit-mine.md) |
| `langspan check --mine -- COMMAND...` | Runs a command against HEAD plus only this session's uncommitted lines, in a temporary tree, and leaves the checkout untouched. | [Check only this session's lines](../usage/commits-in-a-shared-checkout.md#check-only-this-sessions-lines) |
| `langspan land` | Lands your commits on the integration branch behind the repository's gate; with `--onto`, lands named branches behind a recorded check. | [Land and promote](../concepts/land-and-promote.md) |
| `langspan land-queue WORKSPACE --onto BRANCH` | Shows the landings waiting for the push turn. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan land-cancel WORKSPACE --onto BRANCH` | Cancels a waiting landing. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan promote` | Opens or updates the one pull request from the integration branch to the default branch. | [Land and promote](../concepts/land-and-promote.md) |
| `langspan ship BRANCH COMMIT...` | Puts your `commit --mine` commits on a pull-request branch, never forced; with `--pr --title TEXT --body-file FILE [--base BRANCH]`, also opens or updates the pull request through `gh` without merging. | [Ship your commits](../usage/commits-in-a-shared-checkout.md#ship-your-commits-to-a-pull-request-branch) |
| `langspan catch-up` | Brings this checkout's branch up to date with the remote's, file by file: a file nobody edits takes the new version. | [Keep the checkout current](../usage/commits-in-a-shared-checkout.md#keep-the-checkout-current-with-the-integration-branch) |
| `langspan integrate check WORKSPACE --onto BRANCH` | Combines branches outside your checkout and runs a command on the result. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check run WORKSPACE --name NAME -- COMMAND` | Runs a command and records its result for the exact tree. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check status WORKSPACE` | Which recorded results apply to the tree as it is now. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan review` | Read-only local comparison from a reviewed revision to the current candidate: deltas, commit versus tree identity, tree-bound checks, missing evidence, reviewer handoff and unresolved concerns. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan review handoff --summary TEXT` | Records a short local reviewer handoff bound to a revision and carries unresolved concerns forward. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan review resolve ID --disposition KIND` | Marks a recorded review concern resolved only with an explicit disposition and `--evidence` or `--note`. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check auto WORKSPACE` | Runs a check after each session's batch of writes, when turned on. | [Automatic checks](../usage/checks-and-landing.md#automatic-checks-after-a-sessions-writes) |
| `langspan wake enable WORKSPACE --host claude-code` | Starts Claude Code headless, in a Git worktree of its own, for an owner message nobody has taken. Off until enabled; an owner grant. | [Wake an agent](../usage/wake-an-agent.md) |
| `langspan dispatch run --queue FILE --max N` | Keeps up to N agents working through a queue of GitHub issues in this checkout on the selected host (`--host claude-code`, `codex`, or `cursor`) and its own sign-in. Off until `"dispatch": true` is in `config.json`. | [Dispatch agents](../usage/dispatch-agents.md) |
| `langspan dispatch status` | Whether dispatch is on, its loop, and the agents it started that still run. | [Dispatch agents](../usage/dispatch-agents.md) |
| `langspan dispatch record-failure ISSUE ATTEMPT deterministic\|transient --check FILE --definition BLOB --tree TREE --cause TEXT` | Records why a dispatch attempt failed and which inputs the check used. | [Record a failed attempt](../usage/dispatch-agents.md#record-a-failed-attempt) |
| `langspan dispatch retry ISSUE` | Releases a parked issue so dispatch can pick it again in this checkout. | [Record a failed attempt](../usage/dispatch-agents.md#record-a-failed-attempt) |
| `langspan dispatch worker-commit enable\|disable\|status` | Turns on, revokes, or shows the owner-only per-worktree and per-branch worker-commit policy in `worker-commit-policy.json` (`0600`). Off by default. | [Dispatch agents](../usage/dispatch-agents.md#unattended-codex-worker-commits-adr-0062) |
| `langspan dispatch worker-commit request --request-id ID -m MESSAGE [-m MESSAGE]... [--path PATH]...` | Sends one typed commit request from an enrolled Codex worker over its confined per-job Unix socket (`LANGSPAN_WORKER_COMMIT_SOCKET` and `LANGSPAN_WORKER_COMMIT_TOKEN`). Repeat `-m` or `--message` for each paragraph, in order. | [Dispatch agents](../usage/dispatch-agents.md#unattended-codex-worker-commits-adr-0062) |
| `langspan wake disable WORKSPACE` | Turns wake off. | [Wake an agent](../usage/wake-an-agent.md) |
| `langspan check flaky WORKSPACE` | Tests that flipped on unchanged code. | [Tests that flip on unchanged code](../usage/checks-and-landing.md#tests-that-flip-on-unchanged-code) |

## Messages, notes and history

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan message WORKSPACE TEXT` | Sends a message to a session, to everyone, or with `--to-path` or `--to-symbol` to the sessions on a file or name. | [Message delivery](../concepts/message-delivery.md) |
| `langspan handoff SESSION TEXT` | Leaves one line for the next other session. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan ack SESSION MESSAGE` | Marks a message seen. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan messages show WORKSPACE MESSAGE` | Prints a message in full. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan messages status WORKSPACE MESSAGE` | Which sessions a message was delivered to. | [Message delivery](../concepts/message-delivery.md) |
| `langspan messages retract WORKSPACE MESSAGE` | Withdraws a message. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan remember WORKSPACE TEXT` | Keeps a note, optionally about a path or a definition. | [Notes about a definition](../usage/recap-notes-and-messages.md#notes-about-a-definition) |
| `langspan forget WORKSPACE ID` | Removes a note or a standing decision. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan decide WORKSPACE TEXT PATH...` | Records a standing decision that briefings repeat. `langspan decisions` lists them. | [Standing decisions](../usage/recap-notes-and-messages.md#standing-decisions) |
| `langspan recall WORKSPACE QUERY` | Finds remembered notes. | [Recap, notes and messages](../usage/recap-notes-and-messages.md) |
| `langspan recap WORKSPACE` | A bounded account of one workspace: sessions, edits, checks, notes and messages. | [What happened since the last session](../usage/recap-notes-and-messages.md#what-happened-since-the-last-session) |
| `langspan trail WORKSPACE` | The trails ended sessions left. | [The trail a session leaves](../usage/recap-notes-and-messages.md#the-trail-a-session-leaves-when-it-ends) |

## Code index and refactors

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan graph symbol WORKSPACE NAME` | Where a name is defined. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph references WORKSPACE NAME` | Where a name is mentioned. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph impact WORKSPACE PATH` | What a file exports and which files mention it. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph path WORKSPACE FROM TO` | The shortest chains of calls from one name to another, found by name and import path. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph map WORKSPACE` | Areas of the repository: files, exports, languages, and the imports and calls between them. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph blind-spots WORKSPACE` | Files the index can't answer for, and why. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph inflight WORKSPACE` | Exported names other worktrees changed and haven't committed, that this workspace mentions. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph history WORKSPACE NAME` | How a definition changed, and why. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan graph export WORKSPACE --out FILE` | Writes the index to a file. `langspan graph import` reads one. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan plan WORKSPACE --units FILE.json` | Splits planned work into groups that share no file and no name. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan refactor rename WORKSPACE --symbol OLD --to NEW` | Renames a definition and its calls as one edit. Dry run unless `--apply`. | [Common tasks](../common-tasks.md#rename-a-function-and-its-calls) |
| `langspan refactor add-parameter WORKSPACE --symbol NAME` | Adds a parameter and a default argument at each call. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan refactor move WORKSPACE --symbol NAME --to FILE` | Moves a definition to an existing Rust or Go file beside it, and rewrites the paths to it. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan refactor recipe WORKSPACE --name NAME` | Runs `recipes/NAME.json` from the state directory: a list of rename, add-parameter and move steps. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |
| `langspan example list WORKSPACE` | Worked examples kept from sessions whose check passed. `langspan example retire` stops offering one. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |

## Reports

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan` | In a terminal, prints a short status: agents working, who waits for you and the tools connected. Before setup, shows what `langspan setup` would do and changes nothing. Without a terminal, prints the help. | [Watch from a terminal](../usage/the-live-dashboard.md#watch-from-a-terminal) |
| `langspan dashboard`, `langspan live` | Say that these views are retired and name `langspan` and `langspan watch`. | [The live dashboard](../usage/the-live-dashboard.md) |
| `langspan today` | What each session did since local midnight, refusals, checks, landings, and what is still open. | [The day so far](../usage/the-day-so-far.md) |
| `langspan report WORKSPACE` | What coordination did, and what each session did after a refusal. | [The coordination report](../usage/the-coordination-report.md) |
| `langspan report ledger --since TIME` | Over a window of the integration branch: landings, reverts and `Fixes-landed` fix-ups within 7 days, retried tests, CI reruns, and main-red and trunk-red issues, from files `gh` saved. The nightly ledger workflow runs it. | [Nightly ledger workflow](../../.github/workflows/ledger-nightly.yml) |
| `langspan report touches --person LOGIN` | Person-touches per merged pull request, by week, read through `gh` or from a saved file. | [Person-touches per merged change](../usage/person-touches-per-merged-change.md) |
| `langspan count` | Refusals in one month. | [Refusals this month](../usage/refusals-this-month.md) |
| `langspan collisions WORKSPACE` | Refused writes and held commits still to reconcile. | [Collisions](../usage/collisions.md) |
| `langspan collision resolve WORKSPACE ID` | Mark an open collision resolved by hand. | [Collisions](../usage/collisions.md) |
| `langspan git-trouble WORKSPACE` | Git trouble per week, before and after LangSpan. | [Git trouble](../usage/git-trouble.md) |
| `langspan usage` | Tokens per session, host and model, from hooks installed with `--usage on`. | [Tokens per session](../usage/tokens-per-session.md) |
| `langspan tokens --onto BRANCH` | Tokens per merged change. | [Tokens per merged change](../usage/tokens-per-merged-change.md) |
| `langspan briefing stats WORKSPACE` | Which briefed files ended sessions read or wrote, and the files written that no briefing named. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |

## Sharing

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan remote enable WORKSPACE --name NAME` | Publishes this workspace's work summary through the Git remote and receives teammates'. Off until enabled. | [Share context](../usage/share-context-through-a-git-remote.md) |
| `langspan remote disable WORKSPACE` | Stops publishing and removes the published ref. | [Share context](../usage/share-context-through-a-git-remote.md) |
| `langspan remote outbox WORKSPACE` | Shows exactly what is, or would be, published. | [What leaves your machine](what-leaves-your-machine.md) |
| `langspan remote sent WORKSPACE` | Every publication that left the machine, newest first. | [What leaves your machine](what-leaves-your-machine.md) |
| `langspan websocket token NAME` | A token for the opt-in loopback WebSocket; `revoke` withdraws it. | [Coordination protocol](../protocol/README.md) |

## Records and protocol

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan events` | Reads the ordered event log; `events verify` recomputes its hash chain. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan changes WORKSPACE` | Disk and local-branch observations, and how fresh the scan is. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan replay` | Rebuilds the state at an event from the store file, without the coordinator, writing nothing. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan compact` | Deletes events older than N days (default 90) after a snapshot of the state they built. Dry run unless `--apply`. | [Retention](../usage/configuration-and-limits.md#retention) |
| `langspan request JSON` | Sends one raw protocol request. | [Coordination protocol](../protocol/README.md) |
| `langspan conformance run VECTORS -- ADAPTER` | Runs the protocol's test vectors against another coordinator. `langspan conformance adapter` serves the reference one. | [Embedding](../protocol/embedding.md) |
