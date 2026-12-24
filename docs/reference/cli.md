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
| `--request-id ID` | Required by every command that changes state. To retry after an unknown outcome, repeat the same ID and command; a new operation needs a new ID. |
| Dry runs | Commands that write files outside the state directory, such as `install`, `uninstall` and `land`, show the change and write it only with `--apply`. |

## Environment variables

| Variable | Effect |
| --- | --- |
| `LANGSPAN_STATE_DIR` | The state directory when `--state-dir` isn't given. |
| `XDG_STATE_HOME` | The state directory is `$XDG_STATE_HOME/langspan` when neither of the above is set; otherwise `~/.local/state/langspan`. |
| `LANGSPAN_AUTOSTART` | `off` stops a hook, `langspan mcp` or a command from starting a coordinator when it finds none, and a coordinator that nobody needs from ending. |
| `CLAUDE_CONFIG_DIR`, `CODEX_HOME` | Where `install` and `doctor` find Claude Code's and Codex's configuration. `--home DIR` ignores them. |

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
| 7 | The landing didn't get the push turn; nothing was done. |
| 8 | Pushed, but the landing wasn't recorded. |
| 9 | Whether a push happened isn't known; read the output. |

The [error codes](../usage.md#error-codes) name each refusal a command can
return.

## Tasks

Each task command takes the joined
agent's `--session SESSION`. Task changes also take `--request-id ID`.
A successful task command exits 0. A refused change exits 1 and gives the reason.

| Command | What it does |
| --- | --- |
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
| `langspan setup` | Shows one plan (hosts, files, state directory), asks once, applies it, starts the coordinator and runs `doctor`. Hooks Codex has not approved are shown and asked about on their own; `--yes` does not approve them, and `--trust-codex-hooks SET` approves exactly the set shown under that name. `langspan setup repository` sets up landing alone: it shows the remote's default branch and any landing policy, and can create `.langspan/land.json`. Without a terminal it takes `--remote`, `--onto`, `--check` and `--quarantine`, prints the plan and writes it with `--yes`. Landing on the remote's default branch is asked about separately, and with `--yes` needs `--release-branch`. | [Set up in one command](../usage/set-up-in-one-command.md) |
| `langspan install` | Installs the hooks and the MCP server in each host's user configuration. Dry run unless `--apply`; `--skill` adds the skill. | [Connect a native agent](../usage/connect-a-native-agent.md) |
| `langspan uninstall` | Removes only what `install` and `setup` wrote, and stops the coordinator. `--purge` also deletes the state directory and the install script's program. | [Quickstart](../quickstart.md#remove-langspan) |
| `langspan hosts` | Lists each agent host, whether its configuration exists, and its install state. Reads only. | [Connect a native agent](../usage/connect-a-native-agent.md) |
| `langspan doctor` | Says what is and isn't working, each line `ok` or `FIX` with the fix, including working copies lacking lines `HEAD` gained with no live owner. The current folder's workspace (or `--root`'s) comes first; the others share one line, and `--all` checks every one. For such a copy it names the `git stash` command that saves the leftover edit and restores `HEAD`. | [Troubleshooting](../troubleshooting.md) |
| `langspan hooks install HOST` | Installs one project's hooks in that checkout. | [One project](../usage/connect-a-native-agent.md#one-project) |
| `langspan hooks remove HOST` | Removes one project's hooks. | [One project](../usage/connect-a-native-agent.md#one-project) |
| `langspan hook HOST` | The hook a host runs for each event. Not for people to run. | [How LangSpan works](../concepts/how-langspan-works.md) |
| `langspan guidance` | Prints LangSpan's block for `AGENTS.md`. `langspan guidance install` writes it into a file and `langspan guidance remove` takes it out. | [A LangSpan block in AGENTS.md](../usage/connect-a-native-agent.md#a-langspan-block-in-the-repositorys-agentsmd) |
| `langspan git-hook install` | Installs a Git `pre-commit` hook that holds, once, a commit made in a terminal or editor that takes a live session's lines. `langspan git-hook install pre-push` installs the one that [stops an agent's push to the default branch](../usage/checks-and-landing.md#an-agents-push-to-the-default-branch). `langspan git-hook run` is what the hooks call. | [Hold a commit made outside an agent shell](../usage/commits-in-a-shared-checkout.md#hold-a-commit-made-outside-an-agent-shell) |
| `langspan statusline` | Working sessions, requests for input and today's refusals in this repository. Set the character budget with `--width N`. | [A status line in Claude Code](../usage/connect-a-native-agent.md#a-status-line-in-claude-code) |
| `langspan daemon` | Runs the coordinator in the foreground. | [Start the coordinator](../usage/start-the-coordinator.md) |
| `langspan mcp` | Serves MCP over stdin and stdout. | [MCP tools](../usage/mcp.md) |
| `langspan demo` | Shows a real refusal with no agent, then removes everything it made. | [Quickstart](../quickstart.md) |

## Workspaces and sessions

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan status` | Workspaces, sessions, intents and open holds. `langspan status --json` includes a top-level `summary` across all workspaces. `--mine` lists this session's uncommitted lines; `--all` reads every record. | [Commits in a shared checkout](../usage/commits-in-a-shared-checkout.md) |
| `langspan workspace add ID ROOT` | Registers a workspace. A session's first hook does this for you. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan workspace list` | Every workspace, its root, sessions, notes and messages. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan workspace move ID NEW_ROOT` | Rebinds a workspace to a checkout you moved, keeping its history. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan workspace remove ID` | Takes a workspace out of status and briefings. Dry run unless `--apply`. | [Move, switch and remove a workspace](../usage/move-switch-and-remove-a-workspace.md) |
| `langspan session start ID WORKSPACE [--headless]` | Registers or reattaches a session. `--headless` marks it headless: a message to it is handed over. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan session attach-pid SESSION PID` | Observes a session's process (Linux, macOS). | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan session end ID --request-id KEY` | Ends an idle session and records who ended it. Recent activity, a live lease or a bound process without a verified exit prevents ending. | [Line ownership](../adr/0028-line-ownership.md) |
| `langspan adopt SESSION` | Takes over an ended session's uncommitted lines as this session's. | [Take over an ended session's work](../usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work) |

## Coordinate edits

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan admit SESSION PATH...` | Requests a hold on a set of files. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan complete SESSION LEASE` | Completes an admission and ends its hold. | [Try the loop with the CLI](../usage/try-the-coordination-loop-with-the-cli.md) |
| `langspan intent set SESSION PATH...` | Declares work, optionally with a kind such as `rename` and the symbol. `langspan intent end` ends it. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |
| `langspan brief SESSION` | Shows the peer work a session would be told about. In a worker pane, `--wait` waits up to 30 seconds for a directed message from the lead. | [Automatic peer briefings](../usage/automatic-peer-briefings.md) |
| `langspan policy WORKSPACE` | Shows the coordination policies; `policy set` makes a held edit wait or refuse. | [Coordination policies](../usage/coordination-policies.md) |

## Commit, check and land

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan commit --mine -m MESSAGE [-m MESSAGE]...` | Commits only this session's lines. Repeat `-m` or `--message` for each paragraph, in order. | [Commit your own lines](../concepts/commit-mine.md) |
| `langspan check --mine -- COMMAND...` | Runs a command against HEAD plus only this session's uncommitted lines, in a temporary tree, and leaves the checkout untouched. | [Check only this session's lines](../usage/commits-in-a-shared-checkout.md#check-only-this-sessions-lines) |
| `langspan land` | Lands your commits on the integration branch behind the repository's gate; with `--onto`, lands named branches behind a recorded check. | [Land on the integration branch](../concepts/land-and-promote.md) |
| `langspan land-queue WORKSPACE --onto BRANCH` | Shows the landings waiting for the push turn. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan land-cancel WORKSPACE --onto BRANCH` | Cancels a waiting landing. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan catch-up` | Brings this checkout's branch up to date with the remote's, file by file: a file nobody edits takes the new version. | [Keep the checkout current](../usage/commits-in-a-shared-checkout.md#keep-the-checkout-current-with-the-integration-branch) |
| `langspan integrate check WORKSPACE --onto BRANCH` | Combines branches outside your checkout and runs a command on the result. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check run WORKSPACE --name NAME -- COMMAND` | Runs a command and records its result for the exact tree. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check status WORKSPACE` | Which recorded results apply to the tree as it is now. | [Checks and landing](../usage/checks-and-landing.md) |
| `langspan check auto WORKSPACE` | Runs a check after each session's batch of writes, when turned on. | [Automatic checks](../usage/checks-and-landing.md#automatic-checks-after-a-sessions-writes) |
| `langspan check flaky WORKSPACE` | Tests that flipped on unchanged code. | [Tests that flip on unchanged code](../usage/checks-and-landing.md#tests-that-flip-on-unchanged-code) |

## Messages, notes and history

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan message WORKSPACE TEXT` | Sends a message to a session, to everyone, or with `--to-path` or `--to-symbol` to the sessions on a file or name. | [Message delivery](../concepts/message-delivery.md) |
| `langspan handoff SESSION TEXT` | Leaves one line for the next other session. | [Notes and messages](../usage/notes-and-messages.md) |
| `langspan ack SESSION MESSAGE` | Marks a message seen. | [Notes and messages](../usage/notes-and-messages.md) |
| `langspan messages show WORKSPACE MESSAGE` | Prints a message in full. | [Notes and messages](../usage/notes-and-messages.md) |
| `langspan messages status WORKSPACE MESSAGE` | Which sessions a message was delivered to. | [Message delivery](../concepts/message-delivery.md) |
| `langspan messages retract WORKSPACE MESSAGE` | Withdraws a message. | [Notes and messages](../usage/notes-and-messages.md) |
| `langspan remember WORKSPACE TEXT` | Keeps a note, optionally about a path or a definition. | [Notes about a definition](../usage/notes-and-messages.md#notes-about-a-definition) |
| `langspan forget WORKSPACE ID` | Removes a note or a standing decision. | [Notes and messages](../usage/notes-and-messages.md) |
| `langspan decide WORKSPACE TEXT PATH...` | Records a standing decision that briefings repeat. `langspan decisions` lists them. | [Standing decisions](../usage/notes-and-messages.md#standing-decisions) |
| `langspan recall WORKSPACE QUERY` | Finds remembered notes. | [Notes and messages](../usage/notes-and-messages.md) |

## Code index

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
| `langspan plan WORKSPACE --units FILE.json` | Splits planned work into groups that share no file and no name. | [Look up symbols](../usage/look-up-symbols-and-affected-files.md) |

## Reports

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan` | In a terminal, prints a short status: the tools connected, the sessions and their open edits. Before setup, shows what `langspan setup` would do and changes nothing. Without a terminal, prints the help. | [Watch from a terminal](../usage/the-live-dashboard.md#watch-from-a-terminal) |

## Records

| Command | What it does | Guide |
| --- | --- | --- |
| `langspan events` | Reads the ordered event log; `events verify` recomputes its hash chain. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan changes WORKSPACE` | Disk and local-branch observations, and how fresh the scan is. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan replay` | Rebuilds the state at an event from the store file, without the coordinator, writing nothing. | [Retries and recovery](../usage/retries-and-recovery.md) |
| `langspan compact` | Deletes events older than N days (default 90) after a snapshot of the state they built. Dry run unless `--apply`. | [Retention](../usage/configuration-and-limits.md#retention) |
| `langspan request JSON` | Sends one raw protocol request. | [Coordination protocol](../protocol/README.md) |
