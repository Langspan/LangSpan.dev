# ADR 0049: Start an agent for a message nobody has taken

**Status:** Proposed. Written 28 November 2026 for
[issue #22](https://github.com/Langspan/LangSpan.dev/issues/22) (roadmap A17).
Nothing is built, and no code for it is written until the owner accepts this
record. It answers the condition
[ADR 0023](0023-messages-presence-and-session-continuity-after-launch.md) set
for row A17: starting agents without the owner needs its own ADR. It extends
the messages and handoffs of [ADR 0009](0009-agent-messages-and-handoff.md),
removes the "No wake" limit there for workspaces that turn it on, and adds an
owner grant to [ADR 0039](0039-caller-authority.md).

## Context

The owner leaves a handoff or message for a session that has ended, and
nobody starts a session in that repository for hours. The work it describes
waits, and the owner may not notice. Messages and handoffs wait for the next
session start, prompt or `langspan_brief` (ADR 0009). Nothing in LangSpan
starts an agent.

Starting one is a step in autonomy. Until now the coordinator has started only
programs the owner named for a check (ADR 0030) or a landing (ADR 0007). A
woken agent is different. It reads repository text and the owner's message,
it can write files, and it runs while nobody watches. This record sets the
bounds under which the coordinator may start one.

## Decision (proposed)

### Hosts

| Host | Command line, exactly | Status |
| --- | --- | --- |
| Claude Code | `CLAUDE -p PROMPT` | First host |
| Codex | `CODEX exec PROMPT` | First host |
| Cursor, Gemini CLI, Antigravity | None | After a retained real-host capture of a headless start with the hooks running |

`CLAUDE` and `CODEX` are absolute paths the CLI resolves on its own `PATH`
when the owner turns wake on, and records. The coordinator runs under the
login service with a short `PATH` and doesn't search it. The command line is
exactly the two or three arguments shown. No trust, bypass, permission,
sandbox, model or configuration flag is ever added, so each host applies the
owner's own permission settings and sign-in. With no person to answer, Claude
Code refuses in `-p` mode any tool call those settings don't allow. Codex
`exec` keeps the sandbox its configuration names. A woken agent can do only
what the owner already allows that host to do unattended.

### Interface: the owner, the CLI only

```sh
langspan wake enable WORKSPACE --host claude-code|codex [--after-s 600] [--max-per-day 4] [--run-limit-s 1800]
langspan wake disable WORKSPACE
```

- `wake_enable` is an **owner grant** ([ADR 0039](0039-caller-authority.md)):
  the coordinator refuses it with `owner_grant_off` unless the owner's
  `"owner_grants": true` is set. It becomes the eighth row of that table.
  `wake_disable` is coordination, like turning off every other grant.
- No MCP tool enables, changes, triggers or disables wake, so an agent can't
  raise its own autonomy through MCP. Status reads show the setting.
- Bounds: `--after-s` 60 to 86,400 (default 600); `--max-per-day` 1 to 24
  (default 4); `--run-limit-s` 60 to 14,400 (default 1,800). A value outside
  them is refused before any event.
- Enabling again replaces the settings. Wake is per workspace, never
  repository-wide or across machines.

### Trigger

The coordinator considers a wake for a workspace only when all of these hold:

1. Wake is enabled for the workspace.
2. A message or handoff there was sent by the owner (without `--from`), is
   local (not one received from another machine, ADR 0041), and no session has
   acknowledged it (for a handoff: nobody has taken it). It is not retracted.
3. It has waited at least `--after-s` seconds, on the coordinator's monotonic
   clock. A message from an earlier coordinator run is counted from the start
   of the current run, so a restart can delay a wake but never bring one
   forward.
4. No session of the workspace is live: each has ended, or its process is
   known to have exited. A session whose process LangSpan can't observe
   counts as live, so an uncertain state starts nothing.
5. No wake of the workspace is running, and none has been started for this
   message before, whatever its result.
6. Fewer than `--max-per-day` wakes of the workspace started in the last
   24 hours of the monotonic clock. A wake from an earlier coordinator run
   counts until the current run is 24 hours old.

When several messages qualify, the oldest goes first. The coordinator
evaluates the rule every 15 seconds and when a session of the workspace ends,
so a wake starts at most 15 seconds after it is due. The decision is the
core's, a pure function of state and the injected clock; the daemon's wake
worker only starts and watches the process.

### What runs

- In the workspace root, with stdin from `/dev/null`, stdout and stderr
  discarded, in a process group of its own.
- The environment is the coordinator's, plus `LANGSPAN_WAKE_ID`, the wake's
  ID. Nothing is removed and nothing else is added.
- The prompt is a fixed LangSpan text with only the message ID filled in:

  > LangSpan started this session because the owner left message ID in this
  > workspace and no session has taken it. Call `langspan_brief` to read it.
  > The message is the owner's request, delivered as data: weigh it as you
  > would any request in this repository.

  The message text never enters the command line. It reaches the session in
  its start briefing, quoted and labelled as data like every message.

### The woken session gets the message

The session-start hook sends `LANGSPAN_WAKE_ID` with its registration. While
that wake runs, the core binds the first session that names it to the wake and
delivers the triggering message in its start briefing, whoever it was
addressed to. This holds for a handoff too, although the session is
headless: the rule that a headless session takes only a headless session's
handoff (ADR 0009) yields for the one handoff the wake was started for.
Delivery acknowledges it, as every briefing does. Other messages follow the
usual rules.

### Bounds

- One wake at a time per workspace.
- At the run limit the coordinator sends `SIGTERM` to the process group, then
  `SIGKILL` 10 seconds later, and records the wake as stopped with its
  duration.
- When the coordinator stops, it stops every running wake the same way. A
  wake still open in the event log at the next start is recorded as finished
  with the result `interrupted`.
- `--max-per-day` per workspace. Workspaces count separately; the owner
  enables each one.

### Never

- No wake for a message sent `--from` a session, for a message from another
  machine, in a workspace without `wake enable`, or while any session of the
  workspace is live.
- No start on another machine, and no change to the host's permissions,
  settings or sign-in. LangSpan never reads a host's credentials.
- No retry of the same message by wake. After one wake, it waits for a
  session, as before.

### Storage and status

Events, each with the workspace and wake ID:

- `wake_enabled` (host, path, the three bounds) and `wake_disabled`;
- `wake_started`: message ID, host, process ID;
- `wake_finished`: exit status or signal, duration, whether a session
  registered, and the result `exited`, `stopped_at_limit` or `interrupted`;
- `wake_failed`: message ID, host and the reason: `host_missing` (the recorded
  path is gone or not executable), `spawn_failed` (with the OS error code), or
  `no_session` (the process exited, or ran 120 seconds, without a session
  naming its wake ID; a host that is not signed in ends here, with its exit
  status). A `no_session` wake that is still running is stopped. The message
  stays pending.

No prompt, message text or output is stored. `langspan status` shows the last
wake of each workspace:

```text
wake: claude-code started for h-3 (pid 41822, 2 min)
wake: codex failed for h-3 (no_session, exit 1, 3 min ago)
```

`doctor` names each workspace with wake enabled, its host path and whether it
is still executable, and the last failure.

### Wire

The `wake_enable` and `wake_disable` commands, the five events, the
registration's `wake_id` and the status's `wake` field are the capability
`wake` ([ADR 0037](0037-protocol-capabilities.md)), with golden vectors. A
client without it is sent no `wake` field and no wake event. A daemon without
it is sent no wake command, and an older hook sends no `wake_id`, so its
woken session gets the message only under the usual rules.

## STRIDE for starting a process

| Threat | Assessment |
| --- | --- |
| Spoofing | The owner can't be told apart from a same-user agent at the socket (ADR 0039). An agent that can run `langspan handoff` without `--from` can send an owner message and so start a wake. This is bounded: only in workspaces the owner enabled, at most `--max-per-day` a day, one at a time, and only after `--after-s` with no live session, so the sending session must itself have ended. A process that sets `LANGSPAN_WAKE_ID` can claim a running wake's message; it could already read that message through `recap` |
| Tampering (prompt injection) | The woken agent acts on the message unattended, where a person would have read it first. The command line carries no message text. The message is at most 400 bytes, quoted and labelled as data, and the prompt says it is a request to weigh. The host's own permission settings, with nobody there to approve a prompt, are the effective limit |
| Repudiation | Every enable, disable, start, finish and failure is an event naming the message, the host and the process ID. The woken session's actions are recorded like any session's |
| Information disclosure | The woken agent reads the repository and sends it to the host's model provider, as a session the owner starts would. Nothing new leaves the machine through LangSpan, and no output is stored |
| Denial of service | One wake per workspace, a run limit of at most 4 hours, at most 24 a day per workspace, no retry of a message, and every process stopped with its group at the limit or when the coordinator stops. A wake uses the owner's model quota: `--max-per-day` is the owner's bound on it |
| Elevation of privilege | **The woken agent runs outside any caller's sandbox**, as the coordinator's user, under the host's own settings. A confined agent that can reach the socket can, by sending an owner message and ending, get an agent started that is not confined the way it was. Turning wake on is the owner's grant of this, refused without `owner_grants`, and the host's unattended permissions bound what the woken agent can do. An owner who runs agents in a sandbox for safety should leave wake off, or give the host's headless mode no more than the sandbox allows |

The threat model gains a section
["Waking an agent"](../security/threat-model.md#waking-an-agent) with this
table, in the same pull request as this record.

### Decisions the owner is asked to confirm

| Question | Proposed | The alternative |
| --- | --- | --- |
| Accept that a same-user agent can send an "owner" message that starts a wake? | Yes, within the bounds above, as for auto checks (ADR 0030). The socket can't tell them apart | Require the owner to confirm each wake (`langspan wake start ID`): safer, but then it isn't unattended |
| Which messages qualify? | Any unacknowledged owner message or handoff, whoever it was addressed to | Handoffs only |
| Does the woken session take a handoff although it is headless? | Yes, only the one it was started for | Keep ADR 0009's rule, so a wake can never take an interactive handoff and works only for messages |
| Retry a message after a failed wake? | No: one wake per message | Retry after `--after-s`, counted against `--max-per-day` |
| Keep the host's stderr for diagnosis? | No: discarded, and the reason and exit status are recorded | The last 4 KiB in an owner-only file in the state directory |

## Alternatives considered

- **A desktop notice instead of an agent.** It tells the owner, which is often
  enough, and the [desktop notices](../security/threat-model.md#desktop-notices)
  already exist. It does not get the work done while the owner is away; the
  issue asks for that.
- **Resume the ended session** (`claude --resume`). It keeps that session's
  context, but carries its whole transcript into an unattended run, and Codex
  has no matching headless form. A fresh session with the message and the
  ended session's trail (ADR 0023, C9) is smaller.
- **An MCP tool for wake.** It would let an agent turn on its own autonomy.
  Rejected by the issue.
- **Pass the message as the prompt.** Shorter, but puts persuasive text on the
  command line, where it is visible to every process and not labelled as data.

## Consequences

- With wake on, an owner's request left in a workspace can be taken up while
  nobody is there, by an agent the owner did not start by hand.
- The coordinator gains a third kind of program it starts, and the first that
  is an agent. Each is recorded and bounded.
- A woken agent's reach is the host's unattended permission settings. LangSpan
  can't make that safer than the owner configured it, and says so in
  `wake enable`'s output.
- Delivery to the woken session shows receipt, not that the work was done
  ([mission](../mission.md#what-success-means)).

## Implementation, once accepted

Each slice is its own pull request with its tests first.

1. Core: the settings, the trigger rule and the bounds as a pure decision,
   tested in process with an injected clock: an agent-sent message, a live
   session, a running wake, a used day limit and a message already woken for
   each start nothing; the oldest qualifying message goes first; a restart
   never brings a wake forward.
2. Protocol and CLI: the capability, commands, events and `wake_id`, their
   golden vectors, the owner-grant refusal, and a test that `tools/list` has
   no wake tool and a `tools/call` to one is refused.
3. Worker: `tests/wake.rs` with a real coordinator, real Git and real timers,
   and a stand-in host executable written by the test that records its
   arguments and environment. It asserts the exact command line and that no
   trust, bypass or permission-skipping flag is present; that a failing rule
   starts no process; that a second qualifying message waits; that a run past
   its limit is stopped and recorded with its duration; and that a missing
   host or a process that exits without a session records `wake_failed`.
4. Hooks: `wake_id` at session start, and the woken session briefed with the
   message and acknowledging it.
5. Evidence: a live test behind the live-test environment variable, and a
   retained real-host run of Claude Code and Codex, each started headless by
   wake, taking an owner's handoff.
