# Interactive Codex swarm qualification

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
