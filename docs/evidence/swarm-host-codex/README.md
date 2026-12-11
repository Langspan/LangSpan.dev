# Interactive Codex swarm qualification

7 December 2026. The replay's picker steps no longer depend on host order. Its PATH is sealed to the fixture bin, `/usr/bin` and `/bin`. No recorded data changed.

## Registered launcher on 5 December 2026

At `4a79428c`, the CLI refused untrusted project hooks before opening
a swarm. After review of the seven Codex hook commands, a fresh
coordinator saw the launcher and session use `codex-final-1152`.
Event 17 bound member `codex-2` to its native session in pane `%2`.
Asked to identify itself from its brief, the member named its role,
member name and swarm. Stop closed all three panes.
[Native reply, events and binary hash](registered-workspace.json).
[Test results and failure excerpts](verification.md).

## Codex-only workspace on 5 December 2026

In a fresh Git checkout and coordinator, install only Codex project hooks
for `codex-only-1152`. Start two interactive Codex panes with the private
qualification launcher. The binary contains the resolver from `9fb56873`
and the [qualification patch](qualification.diff). The member's seven
project hooks were reviewed in Codex at the canonical checkout path.

The first workspace registration, the swarm and the native session used
`codex-only-1152`. Event 17 bound pane `%2` to its native session.
Asked to identify itself from its startup brief without using tools, Codex
named `codex-2`, its member role, swarm `sb9b717ef` and lead `codex-1`.
Stop closed all three panes. [Native reply, events and binary hash](workspace.json)

On the previous private binary, the replay failed with a derived
`lsh1-root-…` ID where it expected `replay`. All three replay tests
passed with the fixed binary. The conflict test previously opened the
swarm in `team-a` while Codex named `team-b`.

A focused shared-cache run reported 27 passes and one failure.
`a_start_is_refused_before_anything_opens` printed “A reserved session
ID must start with its host name and a dot.” Its inventory omitted the new
conflict test. A build with a worktree-specific compiler wrapper in the
shared target directory included that test and passed all 29 selected tests.

## Permission hook and focus on 5 December 2026

In a fresh checkout on macOS 27.2.1 arm64, Claude Code 2.1.337 led
Codex CLI 0.174.0 in tmux 3.8. Both had project hooks for the same
workspace. The seven Codex hooks went through the native trust review.
The private candidate used the adapter and install changes in `d45d0c9c`
and the existing [qualification launcher patch](qualification.diff).
The candidate build preceded formatting of the install event list.

Codex requested approval to run `/usr/bin/pwd`. While its own prompt was
open, control showed “codex-2 is waiting on you: permission prompt”.
Pressing `w` in control changed the active pane from `%0` to `%2`, where
the approval choices were still visible. Coordinator event 34 named the
rebound session and recorded `permission`. The capture ends before the
owner answers. [Pane observations, binary hash and events](wait.json)

Run `cargo nextest run --test swarm_launch codex_replay` against a
qualification binary (the replay was `replay.py` until December 2026). The fake member sends a start followed by
a permission request through the installed hooks. The test requires a
joined session, reads the control screen and checks the active tmux pane.
Both tests failed against the original private binary (`7c5160c9`).
Both passed against the candidate (`fbba0bb3`).

On 6 December 2026, the replay fixture gained a Codex config with `sandbox_mode = "danger-full-access"` to match the [Full Access capture](../swarm-host-codex-socket/README.md).

The full nextest run through `heavy.sh` failed. It ran 3,795 tests,
with 3,792 passed, 3 failed and 42 skipped. The doc-test command found
zero tests. The TypeScript source contract passed all six tests, and the
Rust wire contract passed all three.

- `codex_registration_covers_patch_shell_and_session_events_only`
  expected the six previous hooks. The exact-list check now requires
  those six plus `PermissionRequest`. All 15 installer regression tests
  passed on the focused rerun.
- `a_start_is_refused_before_anything_opens` and
  `limits_and_reservations_are_checked_before_recording` reached the
  reserved-session prefix check for Codex. A swarm test binary in the
  shared build directory contained the private candidate's host list
  diagnostic and source path. After rebuilding from this checkout, both
  tests passed with their original assertions.

### Codex project hooks in a fresh checkout

With a fresh coordinator, install only Codex project hooks with
`--workspace replay` and run the private launcher with `--lead codex`.
It registered the checkout as `lsh1-root-2bf6c92358d9e06d4715bf5f6110b1ba`.
The first hook used the configured ID `replay` and returned
`invalid_path: workspace root overlaps an existing physical workspace; reuse its ID`.
The log contained `swarm_member_started` and no join or rebound.
Installing Claude project hooks for the same workspace made the replay
join. The shared launcher consults Claude's project registration before
it derives a workspace ID. The Codex offer remains withheld.

### Commit refusal

ADR 0062 requires an owner grant for unattended worker commits. In the
recorded member run, Git exited 128 because the Codex sandbox denied
creation of `.git/index.lock`. HEAD stayed at the fixture's initial commit.
This is the expected outcome. The capture establishes sandbox enforcement
and contains no LangSpan admission refusal for that command.
[Commit tool output](qualification.json)

## Original qualification

On 5 December 2026, Codex CLI 0.174.0 joined a private qualification build as
a lead and as a member. Codex showed a permission prompt while the control
pane reported “No agent is waiting on you”. Pressing `w` kept focus on the
control pane. This fails the permission-wait acceptance criterion in #1152.
The launcher offer remains withheld.

The runs used macOS 27.2.1 arm64, tmux 3.8, Claude Code 2.1.337, a fresh
main checkout and an isolated coordinator. The driver installed project hooks
for both hosts. It reviewed the six Codex hooks and a SessionStart observer in
the native hook review screen in a disposable Codex home. The observer kept
the event, session ID, checkout, source and the names of three environment
variables present in its process.

## Launch environment

With a Codex background server already running outside the swarm, the pane
process had all three variables but its native hook received only `TMUX_PANE`.
Starting the background server from the pane produced all three. Running
`codex --no-daemon` also produced all three with a server already running.
These three probes used the shared gate with a Claude reservation and an
executable shim that replaced itself with interactive Codex. They measured
environment propagation. [Environment captures](environment.json)

## Membership and permission

The qualification binary added the Codex registry entry, host selection,
member name, session prefix and interactive argv to the gate. The host
command was `codex --no-daemon`. The driver applied the qualification diff with `git apply --unidiff-zero`.
The temporary build omitted Codex preflight.
The checkout already had trusted hooks. [Exact qualification diff](qualification.diff)
and [coordinator events, native brief excerpts and permission observation](qualification.json)

- **Member.** The coordinator recorded the pane and then one rebound to
  the Codex session. The first prompt asked for the name, role and swarm ID.
  Codex reported all three. The Claude lead exited at folder trust during
  this first run. In a second fresh checkout a live Claude lead sent
  “Worker check 1152”. The Codex member quoted that message in its next
  turn. The coordinator recorded delivery through its briefing.
- **New session.** The driver claimed task `t1` through the CLI, typed
  `/new` in the same pane, and submitted a prompt. The next native session
  received the brief and owned the claimed task. The replaced session's
  task-list call returned `not_swarm_member`. The driver stopped this swarm.
- **Commit.** The Codex member tried an empty commit in its ordinary
  sandbox. Git exited 128 when it could not create `.git/index.lock`. The
  checkout stayed at its initial commit.
- **Lead.** After fixture folder trust, a real Claude member joined under
  a Codex lead. The lead received the roster as a developer message and
  reported its role. Its attempt to message Claude reached a native prompt
  for approval to access the coordinator outside the sandbox.
- **Jump.** With that prompt open, the driver selected the control pane and
  pressed `w`, then `?`. The key help opened and the active pane remained
  the control pane. The coordinator's last waiting observation had cleared
  the previous idle state. No permission observation followed.
- **Refusals.** Driver attach requests against the live members were refused
  for a mismatched pane, another workspace and a session that already
  belonged to the other member. Codex then exited through `/exit` with
  status 0. The coordinator recorded `session_ended` for the member.
