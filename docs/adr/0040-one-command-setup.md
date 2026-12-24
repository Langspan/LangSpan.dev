# ADR 0040: One command to set up, a login service and an on-demand coordinator

**Number:** This ADR was 0035, a number two others shared, until 28 November
2026 (issue #633). Earlier text that cites "ADR 0035" for setup, the login
service or the on-demand start means this one.

**Status:** Implementation decision, 26 November 2026. Issue
[#159](https://github.com/Langspan/LangSpan.dev/issues/159), part 1:
`langspan setup`, the login service and the on-demand start. The install
script and the Homebrew tap follow in a later change. Narrows part of I6
([ADR 0025](0025-distribution-lifecycle-and-store-beyond-the-first-release.md)).
Tested on Linux with a temporary home, real hook and daemon processes, and a
stand-in `systemctl` (`tests/setup.rs`); the unit is checked with
`systemd-analyze verify` where installed. The LaunchAgent is covered by a unit
test of its generated plist only: macOS was not run. No run on a real login
session, through a logout or a reboot, is retained yet.

## Context

Getting from a binary to coordinated sessions took three steps: `langspan
install --apply` for the hosts, `langspan daemon` in a terminal kept open, and
the skill as a separate flag. Nothing started the coordinator after a reboot,
and a hook that found none gave no decision and no briefing. Each step loses
people who wanted to try LangSpan.

## Decision

**`langspan setup`** prints one plan, asks once, then applies it:

1. The state directory, then the dry run of `langspan install --skill` for
   the hosts found (or `--hosts`), without its "run with --apply" hint.
2. The coordinator: the login service file in full, or why there is none.
3. `Set this up? [Y/n]` on stderr. `--yes` skips the question. With standard
   input not a terminal and no `--yes`, setup prints the plan, says nothing
   was changed, and exits 0.
4. It applies the install, creates the state directory owner-only, writes
   and starts the service (or, with none, starts a coordinator on demand),
   and runs `langspan doctor`. If the service file changed after the plan
   was shown, setup writes nothing to it and says to run setup again.

When no file would change, the service file matches and the service runs (or,
with no service, a coordinator accepts connections), setup prints `Already
set up; nothing to change.` and changes nothing. `--apply` and `--json` are
refused; `--skill` is refused because it is always on.

**The login service** runs the installed binary as `langspan daemon
--state-dir DIR`, with DIR the absolute state directory setup resolved,
restarts it after a failure, and appends its output to `daemon.log` in DIR.
Setup creates that log owner-only before the manager opens it.

| Platform | File | Started by | Restart |
| --- | --- | --- | --- |
| macOS | `~/Library/LaunchAgents/dev.langspan.coordinator.plist` | `launchctl bootout` (ignored when nothing is loaded), then `launchctl bootstrap gui/UID FILE`; `RunAtLoad` starts it at each login | `KeepAlive` with `SuccessfulExit` false |
| Linux | `$XDG_CONFIG_HOME/systemd/user/langspan.service` (default `~/.config`) | `systemctl --user daemon-reload`, `enable`, `restart`; `WantedBy=default.target` starts it at each login | `Restart=on-failure`, `RestartSec=5` |

Each file carries a marker line. A file at that path without it stops setup
before anything is written, and `uninstall` leaves it in place. The unit
refuses paths with whitespace, quotes, a backslash, `%` or `$`, which systemd
would split or expand. Both files set `PATH` to the directories of the `PATH`
setup ran with, so an automatic check finds the tools the user's shell finds
(`cargo` under `~/.cargo/bin`, for example) rather than the manager's default.
A relative directory, or one holding a control character, a quote, a
backslash, `%` or `$`, is left out; with none left, the file sets no `PATH`.
Both files also keep each of `CLAUDE_CONFIG_DIR` and `CODEX_HOME` that setup
ran with, made absolute against setup's working
directory, so the coordinator's host checks read the directories setup
installed into rather than the defaults. The unit refuses one holding a
control character, a quote, a backslash, `%` or `$` instead of dropping it,
since dropping it would point the checks at another directory. A coordinator
started on demand keeps the same two, also made absolute against its
caller's working directory, since it runs in `/`. `GEMINI_CLI_HOME` was kept
too until 8 December 2026, for removing an earlier Gemini CLI install, which
LangSpan no longer does ([ADR 0033](0033-gemini-cli-adapter.md)).
Every manager command is bounded to 10 seconds. Linux
without a reachable user manager (`systemctl --user show` fails), another
platform, or `--home` (a home that is not the login user's) gets no service;
setup says so and starts a coordinator on demand instead.

`langspan uninstall --apply` stops the service (`launchctl bootout` or
`systemctl --user disable --now`) and removes the file; its dry run says it
would. With `--home` it removes the file only. With no host configuration
left, uninstall still removes the service.

**The on-demand start.** A hook or `langspan mcp` that finds no coordinator
accepting connections, where no service file of LangSpan's names its state
directory, starts `langspan daemon --state-dir DIR` itself:

- **One coordinator.** The daemon's existing lock on `daemon.lock` already
  makes a second one exit before it touches the socket. On top of that, a
  caller starts a process only while it holds `autostart.lock`, checks again
  under it, and records the start on the sleep-inclusive monotonic clock
  (`crate::time::clock`). A coordinator that became ready clears
  the record. Within 30 seconds of a start that never did, no caller starts
  another, so a coordinator that cannot start costs each hook a lock and a
  small read, not a process and a wait. A record from before a reboot is
  larger than the clock and is ignored.
- **Bounded.** A hook spends at most half of what is left of its budget on
  this, including waiting for the lock and for the new coordinator to accept,
  then handles its event as before. `langspan mcp` waits at most 2 seconds.
- **Detached.** Its own process group; standard input and output are
  `/dev/null`, so the host never waits on the hook's output pipe; standard
  error appends to `daemon.log`; the working directory is `/`. Its
  environment keeps only `HOME`, `PATH`, the locale, `TMPDIR`, `XDG_*`,
  `USER`, `LOGNAME`, `SHELL`, `HOSTNAME`, `SSH_AUTH_SOCK`, `GIT_SSH`,
  `GIT_SSH_COMMAND`, the desktop session variables notices need,
  `LANGSPAN_STATE_DIR`, and the host configuration directories
  `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, so the
  coordinator's host checks read the directories the host uses. A host's API
  keys and tokens are not passed on. Setup with `--home DIR` starts it with
  `HOME` set to `DIR` and without those directory overrides, `XDG_STATE_HOME`,
  `XDG_CONFIG_HOME` or `LANGSPAN_STATE_DIR`, as `--home` ignores them, so its
  host checks read `DIR`. `PATH`, `CLAUDE_CONFIG_DIR` and `CODEX_HOME` are
  the ones setup ran with, kept in `setup-environment.json` in the state
  directory, so the first hook to come does not choose them for all agents.
  Without that file they are the caller's.
- **Outside a sandbox.** A process keeps the sandbox of the one that started
  it. A caller with `CODEX_SANDBOX`, `CODEX_SANDBOX_NETWORK_DISABLED` or
  `SANDBOX_RUNTIME` in its environment starts none; Codex runs its hooks and
  `langspan mcp` outside its sandbox, so they still do.
- **Logged.** The caller writes one structured line to its stderr
  (`coordinator_started` with the process ID, or `coordinator_not_started`
  with the reason), and one line to `daemon.log`. A `daemon.log` over 8 MiB
  is moved to `daemon.log.1` before a start.
- **Off switch.** `LANGSPAN_AUTOSTART=off` turns it off.

**The end.** A coordinator nobody needs ends by itself, five minutes after
the last of these was true: an agent's process lives, a client is connected
or listens, an automatic check runs, a command holds a file, a lander works,
or a piece waits to land. The next hook starts one. With
`LANGSPAN_AUTOSTART=off` in its environment it stays, as no hook would. A hook
whose call finds the coordinator gone, also in the moment it ends, starts one
and repeats the call with the same request ID, within the same time limit.

## Consequences

- A source build works without a terminal kept open: the first hook starts
  the coordinator.
- An on-demand coordinator that is running when setup installs the service
  keeps the lock; the service fails and retries every five seconds (systemd)
  or ten (launchd) until it can take over. Setup's plan does not stop it.
- The hook's hot path gains one nonblocking connect when the coordinator is
  running, and a small bounded file read when it is not.
- `daemon.log` has no rotation under the login service; only the on-demand
  start moves a large one aside.
- Still to retain: a real macOS login with the LaunchAgent, a real Linux
  user manager, and a logout or reboot that brings the coordinator back.

## Verifying a guided connection

The guide records the selected host and physical checkout under the owner's
state directory. When configuration changes, a new attempt starts. It
remembers sessions already registered there, so their hooks cannot supply
evidence for this attempt. A successful start hook from a new session
records its ID. A successful `langspan_brief` call for that ID from an MCP
server started in this checkout after the attempt began completes verification.
The guide resumes from these records. If two sessions start during one
attempt, ask the most recently started one for the briefing.

## Terminal setup and Live

Offer the native guide through bare `langspan` and `langspan setup
--interactive`, and the local read-only dashboard through `langspan live`. The
guide uses the same planner and guarded writes as scripted setup. Live reads
the web dashboard's local projections and uses its own terminal renderer. The
browser keeps its existing entry point.

On 3 December 2026 the owner asked for Live to replace the web dashboard.
Live now carries the Live view's lanes, its file details ("More about this
file"), the Not coordinated card with its commands to copy, and the Value
view. Moments, Replay, the demo and the phone page remain in the browser
only; retiring the browser view is a later decision that has to settle each.

On 2 December 2026 the owner decided that bare `langspan` opens the native
guide without waiting for the five-developer review. The typed-prompt guide
remains the fallback when standard input or output is not a terminal, or the
terminal is smaller than 58 × 14. The
review was never run; its plan was removed on 23 December 2026 and is in the
Git history.

On 3 December 2026 [ADR 0063](0063-start-a-crew-from-langspan.md) changed
what bare `langspan` opens. In a terminal it opens the terminal interface,
no longer called Live, once an agent is set up on the computer, and the guide
first otherwise, ending in the interface. `langspan setup --interactive`
always opens the guide, and `langspan live` stays as an alias.

**Amended 4 December 2026.** Call the screen after setup the *terminal interface*
in the feature map and setup guide. `langspan live` remains a command alias. The
browser dashboard keeps its own entry point. Revisit when a real terminal opens a
different screen or the supported alias changes.
[ADR 0063](0063-start-a-crew-from-langspan.md)

**Amended 14 December 2026.** Bare `langspan` opens the TUI with onboarding on first run. For at least one release train, `langspan setup --interactive` prints that entry point and exits successfully. Plain `langspan setup` continues to preview and apply its plan.

**Amended 23 December 2026.** LangSpan has no screen of its own. In a terminal, bare `langspan` prints a short status once a tool is connected, and before that the plan `langspan setup` would apply, with nothing changed. `langspan setup` still shows its plan and needs one explicit yes, or `--yes`. It adds the status line to tools that have none and keeps an existing one. `langspan live` prints a retirement notice.
