# ADR 0039: What authority each command needs

**Status:** Implementation decision, 27 November 2026
([issue #334](https://github.com/Langspan/LangSpan.dev/issues/334); its
enforcement is [issue #335](https://github.com/Langspan/LangSpan.dev/issues/335)).
Adds to [ADR 0001](0001-local-coordination.md)'s local trust boundary.

## Context

The coordinator identified no caller. Access rested on the `0700` state
directory and the `0600` socket, and every client got the owner's full command
set, including the commands that make the coordinator run a program, read or
write a file at any path, publish to a remote or delete history.

The threat model accepted this because any process of the same user could
change those files directly. That reasoning doesn't cover a caller its host
confines: an agent whose sandbox stops it running programs outside it, writing
outside its workspace or reaching the network, but which can still connect to
the socket. The coordinator runs outside that sandbox. Asking it to act is a
confused deputy: the confined caller borrows the owner's authority. Which host
sandboxes allow the connection has not been tested. "Set through the CLI only"
meant there is no MCP tool, and read like an access control it wasn't.

## Decision

**Every command has one of two classes**, given by one exhaustive `match` in
the core (`langspan_core::authority`). A new `Command` variant doesn't compile
until it has a class.

- **Coordination**: records or reads coordination state. Any client of the
  socket may send it.
- **Owner grant**: the coordinator acts beyond that state with the owner's
  authority. Nine commands:

| Command | CLI | Why |
| --- | --- | --- |
| `auto_check_enable` | `langspan check auto WORKSPACE -- COMMAND` | Runs a program after a session's writes. |
| `remote_enable` | `langspan remote enable` | Sends work metadata off the machine. |
| `graph_export` | `langspan graph export` | Writes a file at any absolute path. |
| `graph_import` | `langspan graph import` | Reads a file at any absolute path. |
| `set_policy` | `langspan policy set` | Changes the safety control every session's admission meets. |
| `workspace_remove` | `langspan workspace remove` | Ends a workspace's sessions, notes and messages. |
| `compact` | `langspan compact` | Deletes events and receipts. |
| `wake_enable` | `langspan wake enable WORKSPACE` | Starts an agent unattended for an owner message nobody took ([ADR 0049](0049-wake-an-agent-for-an-untaken-message.md)). |
| `observe_wake` | None: the coordinator's own wake worker | Records a step of a wake, so no other client can end or claim one. |

The class is per command, not per argument: a dry run of `compact`,
`workspace_remove` or `graph_import` is an owner grant too, so one rule covers
each command. Turning a grant off (`auto_check_disable`, `remote_disable`,
`wake_disable`) and
`workspace_move`, which rebinds a workspace only to a checkout of the same
repository, are coordination.

**The coordinator answers only its owner.** On accept it reads the peer's user
from the socket (`SO_PEERCRED` on Linux, `getpeereid` on macOS) and closes a
connection whose effective user isn't its own, or whose user it can't read,
logging `peer_refused`. The owner-only directory already keeps other users out;
this holds if that directory is ever opened.

**An owner grant needs the owner's setting** (in force since
[issue #335](https://github.com/Langspan/LangSpan.dev/issues/335), the owner's
choice of this mechanism). The coordinator carries one out only while
`"owner_grants": true` is in `config.json` in the state directory, read again
for each owner-grant request before it is queued, so the owner turns it on and
off without a restart. Otherwise, or when the file can't be read or isn't
valid, it refuses with the error `owner_grant_off`, which says what the command
does and names the setting, and logs `owner_grant_refused` with the request ID
on stderr. A refusal records no event or receipt, so the owner retries with the
same request ID. The error is an ordinary error reply, so no protocol version
changes. The setting is not on the wire, in a hook or in an MCP tool: a
confined caller that can reach the socket but can't write the state directory
can't turn it on.

**The owner can confirm one owner grant at a terminal instead**
([issue #1267](https://github.com/Langspan/LangSpan.dev/issues/1267), 10
December 2026). The authority is the right to write the state directory, as
for `config.json`. The terminal is not an authority: the coordinator can't tell
whether a person is at its client's terminal, and an agent's tool shell may run
on a pseudo-terminal (a Codex unified exec, tmux or `script`). The terminal
check only keeps the CLI from prompting automation that runs without one. When
`langspan` gets `owner_grant_off` for one of these commands, `check auto`
included, and its stdin, stdout and stderr are all a terminal, it asks once,
naming the command and what it does. Only a typed `yes` confirms. The CLI then
writes `owner-confirm-HASH.json` in the state directory, where HASH is the
SHA-256 of the request ID. The file is owner-only and holds the request ID, the
command and the time it was written. Then the CLI sends the same request again.
The file holds the command as it goes on the wire, after the client's
redaction, so the client and the coordinator compare the same form. The
coordinator carries out a request only if that file is this user's, owner-only,
not a link, at most 30 seconds old, and names that request ID and command. An
older file is removed, so one a killed CLI left can't be used later. The
request uses the file up, and the CLI removes only its own file if the
coordinator didn't use it. A confined caller that can reach the socket but
can't write the state directory can't confirm. Hooks and the MCP server never
prompt. A caller without a terminal, such as a pipe, gets the refusal unchanged
and no prompt. A process of the owner that can write the state directory could
answer the prompt on a pseudo-terminal, or write the file itself, but it could
also edit `config.json`, so this grants it nothing new.

## STRIDE at the socket

| Threat | Treatment |
| --- | --- |
| Spoofing | Another user's connection is refused by its kernel-reported user. A same-user client can claim any session ID, as before. |
| Tampering | Coordination commands can record false facts, as before; an owner grant can't change what runs, what leaves the machine or what is deleted without the owner's setting or confirmation. |
| Repudiation | A refused peer is logged with its user ID. Owner grants carried out are recorded as before. |
| Information disclosure | Unchanged: any same-user client reads the coordination state. Index export, the one command that writes it to a path, is an owner grant. |
| Denial of service | A refused peer is closed at once and holds no client slot past the check. A same-user client can still fill the slots. |
| Elevation of privilege | A confined same-user caller is limited to coordination until the owner's setting allows owner grants, or the owner confirms one request at a terminal. Both need a write to the state directory, which a confined caller can't make. A same-user caller that can write there is the owner as far as LangSpan can tell, with or without a pseudo-terminal. |

## Consequences

- No coordination command changes. Each owner-grant command refuses until the
  owner allows it, which is a breaking change for scripts that run them.
- While the setting is on, any same-user client can send owner grants. The
  owner can turn it on for one command and off again.
- A caller that can write the state directory, or run unconfined as the owner,
  is the owner as far as LangSpan can tell. The control holds against a caller
  confined away from the state directory, not against the owner's own
  unconfined processes.
- Which host sandboxes can reach the socket is open evidence in the
  [threat model](../security/threat-model.md).
- `tests/owner_grants.rs` sends every owner grant's command vector to a real
  coordinator as a plain socket client: refused without the setting, carried
  through with it, refused again once it is off. A new owner grant is tried
  through its vector, and the test fails until its list, like this ADR's table
  and the usage page, names it.
