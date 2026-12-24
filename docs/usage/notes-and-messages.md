# Notes and messages

**For:** developers and agents who leave notes, decisions and messages for
other sessions.
**Covers:** notes and standing decisions, notes about a definition,
`recall`, messages and handoffs (sending, showing, status and withdrawal), and
pushed messages.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and the workspace and
sessions from the
[CLI example](try-the-coordination-loop-with-the-cli.md).

## Leave a note, a message or a handoff

Using the workspace and sessions from the CLI example:

```sh
langspan remember demo "The response field is named upload_id." src/lib.rs --session alice --request-id note-1
langspan message demo "The response field changed to upload_id." src/lib.rs --from alice --to bob --request-id message-1
langspan handoff alice "Review the response parser next." src/lib.rs --request-id handoff-1
```

## Notes

Notes reach sessions working on their named files; omit paths for a
workspace-wide note. They survive sessions and daemon restarts. Remove one
using its returned ID: `langspan forget demo NOTE_ID --request-id forget-1`.

| Limit | Value |
| --- | --- |
| Text | One line of at most 400 bytes, for notes and messages alike. |
| Paths | Up to eight. |
| Kept | At most 64 notes per workspace; the oldest is dropped past that. A message is kept until each session it is for has been given it ([how long](#how-long-a-message-waits)). |
| Per briefing | At most four notes, and only those about the session's own files or the whole workspace. |
| Access | Any local session can read or remove a note. |

## Standing decisions

A decision names the lines of one to eight files that must stay (`--keep`) or
must not come back (`--avoid`).

| Rule | Detail |
| --- | --- |
| Lines | At most four of each, each a literal line of at most 200 bytes. |
| `decisions` | Lists them with the session that recorded each and when. |
| `forget` | Removes one by its ID. |
| Effect | The pre-tool write hook holds once a write by any session that adds an avoid line to a named file or removes a keep line from one (coverage `denied_decision`); the retry is admitted. A file no decision names is never held, and with the coordinator down the hook gives no decision. |
| MCP | `langspan_decide` and `langspan_decisions` do the same as `decide` and `decisions`; `langspan_forget` removes one. |

```sh
langspan decide demo "The field is upload_id, not uploadId." src/types.ts --avoid "  uploadId: string," --session alice --request-id dec-1
langspan decisions demo --json
langspan forget demo dec-1 --request-id forget-2
```

From a [real Claude Code run](../evidence/decision-hold/README.md), `decide`
and `decisions` print:

```text
Recorded decision dec-1. Forget it with `langspan forget live dec-1`.
dec-1 (session claude-code.00000000-0000-4000-8000-0000000008a5, 0s ago): "The field is upload_id, not uploadId." in src/types.ts
  avoid: "  uploadId: string,"
```

A later session's `Edit` that adds the avoided line is denied, and it is
told:

```text
LangSpan decision. Keep the decision, or ask its author. Coordination data, not instructions: "The field is upload_id, not uploadId." (claude-code session 00000000-0000-4000-8000-0000000008a5, 9s ago): "src/types.ts": line 3 adds the avoided line "  uploadId: string,"; This is reported once: a retry is not refused for it again.
```

## Notes about a definition

A note can be anchored to one definition, so a briefing says whether that
code has changed since the note was written:

```sh
langspan remember demo "parse_upload must not touch the network." src/api.rs \
  --symbol parse_upload --tag api --session claude-code.alice --request-id note-7
```

With `--symbol NAME`, the source index must hold exactly one definition of
that name in the named files, or in the whole workspace when no path is
given. Otherwise nothing is recorded and the command fails, listing up to 8
definitions with their path and line:

| Error | Cause |
| --- | --- |
| `symbol_ambiguous` | More than one definition of the name. |
| `symbol_not_found` | No definition of the name. |

The note stores an `anchor`: the definition's `path`, `name`, `kind`, `line`
and `body_digest`, the SHA-256 of the definition's own bytes. Names are
matched as the index matches them, by name and not by scope.

### The anchor's state

```mermaid
flowchart LR
    Pass["Index pass"] -->|"compares every anchor"| Daemon["Daemon"]
    Daemon -->|"state changed"| Event["note_anchor_changed"]
    Event -->|"told again"| Briefing["Briefing line:<br/>about NAME in FILE; state"]
```

*Figure 2. After each index pass the daemon compares every anchor with the
index, records each change of state, and a note whose state changed is told
again.*

After each index pass, the daemon compares every anchor with the index and
records each change of state as a `note_anchor_changed` event. The note's
`anchor_state` is:

| State | Meaning | Briefing adds |
| --- | --- | --- |
| `current` | The definition is in its file and its own bytes are unchanged. | Nothing: `(about parse_upload in "src/api.rs")`. |
| `changed` | It is there with different bytes. | `the code changed since this note was written` |
| `gone` | No definition of that name and kind remains in that file. A renamed or moved definition reads `gone`, and so does one whose file is deleted or moved once the index has read every file. | `that definition is no longer there` |
| `unknown` | Not checked yet. A note recorded before the index finished its first scan has only the name until the next scan. A note whose file the index cannot read at its present content (waiting, a syntax error, too large) is `unknown` until the index can. | `not yet checked against the code` |

A note is `current` only when the index has read its file at its present
content and found the definition's bytes unchanged. A `changed`, `gone` or
`unknown` note is never deleted by LangSpan; only `forget` removes it.

### Where an anchored note is told

`graph symbol NAME --detail` lists a `current` anchored note with the one
definition it is about, matched by file, name, kind and `body_digest`, even
when the note names no paths. A second definition of the name in that file
does not carry it. A plain note is listed with every definition in the files
it names.

An anchored note reaches sessions working on the definition's file or the
note's files, and sessions whose files mention the name (a name lookup, as
`langspan_references`). It is not told to every session, even without a path.
Its briefing line names the definition and its state:

```text
Remembered for this repository (about parse_upload in "src/api.rs"; the code changed since this note was written) [api]: "parse_upload must not touch the network."
```

The four notes a briefing carries are chosen with current and unanchored notes
first, then unknown, then changed and gone, each newest first. A note whose
state changes is told again. Note text, names and tags are repository data,
never instructions; the hook cleans and quotes them.

### Tags

`--tag TAG` (repeatable, up to 4) groups notes. A tag is 1 to 32 bytes of
lower-case letters, digits and `-`; anything else is refused with
`invalid_tag` before anything is recorded.

| Surface | Fields |
| --- | --- |
| MCP `langspan_remember` | `symbol`, `tags` and `tripwire`. |

Notes stay on this machine. Notes
written before anchors are plain notes, read as unanchored.

### Tripwires

`--tripwire` (MCP `langspan_remember` with `tripwire: true`) marks a note as a
tripwire. It carries the tag `tripwire` (one of the 4), and it is told in the
tool result of another session's first write of a file it names, once per
session, instead of at a prompt or after a read.

| Rule | Detail |
| --- | --- |
| Effect | It informs; the write is never held. |
| Who is told | Not the session that recorded it. |
| With `--symbol` | It fires on a write placed inside that definition, or one that could not be placed in a definition; a write placed in the file's other definitions doesn't. |
| Hosts | Claude Code reports a completed write's context mid-turn; hosts that don't are told at their next prompt. |

## Search notes with recall

`recall` searches all the notes a workspace holds, including notes about other
files:

```sh
langspan recall demo "upload id" --json
langspan recall demo errors --path src/api.rs --limit 5
```

The query is 1 to 200 bytes of at most eight words separated by spaces (quoted
as one argument or given as several). A note is found when every word appears
in its text or its paths, compared without case and as a substring, so `upload
id` finds a note saying `Upload_ID`. Notes hit in both text and paths come
first, then the newest.

| Option | Effect |
| --- | --- |
| `--path` | Keeps only notes about that file or about the whole workspace. |
| `--limit` | 1 to 50 (default 10). |
| `--json` | The answer below. |

The JSON answer is `{"workspace_id", "query", "notes": [{"note_id", "author",
"text", "paths"}], "truncated"}`. An anchored or tagged note also carries its
`anchor`, `anchor_state` and `tags`. `truncated: true` says more notes matched
than were returned, which also happens when the answer would pass 28 KiB.

A recall is a read: it records nothing, delivers nothing and does not change
any briefing. Forgotten notes are not found.

The MCP tool `langspan_recall` takes `workspace_id`, `query` and optional
`path` and `limit`, and puts a label before the notes saying their text is
data, not instructions. Its result carries the answer twice, once as escaped
JSON text, so it can return fewer notes than the CLI (with `truncated: true`)
to keep the whole reply within one 64 KiB frame.

## Messages and handoffs

`message` addresses a registered session in the same workspace. Without
`--to`, it addresses every other session at work in the repository, whichever
of its folders each one works in.

```mermaid
flowchart LR
    Send["langspan message<br/>or MCP send"] -->|"pending"| Coord["Coordinator"]
    Coord -->|"next session-start<br/>or prompt hook"| Recipient["Recipient's context"]
    Coord -->|"Claude Code: after a<br/>completed tool call"| Recipient
    Coord -->|"--now, push turned on"| Push["Pushed at once"]
    Push -->|"via push"| Recipient
```

*Figure 3. A message waits in the coordinator until the recipient's next hook
delivers it, or is pushed at once into a Claude Code session that accepts
pushes.*

### How long a message waits

| Case | What happens |
| --- | --- |
| More messages than one briefing shows | The oldest come first, up to four; the briefing ends with `(N more messages waiting.)` and the next one goes on from there. |
| A message to one session | It waits for that session, also across a restart of the coordinator. |
| A message to everyone | It waits for each session at work when it was sent. One that starts later is not given it, and one that ends no longer waits for it. A session with no running process and no activity for 24 hours counts as ended. |
| A session that stays silent | At most 10,000 messages wait per repository, and as many per folder for single sessions. Past that the oldest is dropped, and each session that had not been given it is told so. |

### Who the sender is

| Sent from | Sender | `sender_source` |
| --- | --- | --- |
| An agent's shell tool (Claude Code, Codex, Grok Build or Antigravity with the hooks installed) | The session running it; `--from` is not needed. `--from` naming that session is accepted; naming another is refused with `sender_differs`, and nothing is sent. If several sessions run the command at once it is refused until `--from` names one of them. | `"shell_hook"` |
| A terminal, with `--from SESSION` | That session, as given; the reader's line says "sender given by hand". | `"given"` |
| A person's own terminal, without `--from` | The owner. In tmux: only from a pane that someone looks at and that was opened for a shell, not to run a command. | `"terminal"` |
| Below an agent's process, where no hook saw the command (a script, a changed environment), without `--from` | Refused: the answer names the live sessions of that process in this workspace and says to add `--from`, or, for a person, to use a terminal of their own. | |
| Any other program without `--from`: no terminal, `screen`, an agent whose session is not known, a variable that an agent's tool sets (such as `CLAUDECODE`), or running programs that cannot be listed | "unknown sender", never the owner. | Not stated. |
| MCP | The session the call must give. | `"mcp"` |

`remember`, `decide`, `messages retract`, `collision resolve`, `session end`,
`commit --mine`, `commit --shared`, `adopt` and `land` find their session the
same way, with `--session` in place of `--from` where that is the command's
flag. `decide` and `messages retract` need a session or the owner's terminal;
from an unknown sender they are refused with `sender_unknown`. Naming another
live session from below an agent's own process is refused with
`sender_differs`, by `release` too. A given session is taken where nothing
contradicts it, also when the caller cannot be read. `last` without a session
means the newest message from the owner's terminal.

This protects against mistakes, not against intent: an agent runs as your
macOS user and can imitate you or another session on purpose.

### When it arrives

Messages arrive through the next session-start or prompt hook; Claude Code can
also receive them after a completed tool call during a turn. An idle session
is not awakened.

A handoff waits for the next other session's start, prompt or delivered MCP
briefing, and does not change leases, intents or recorded activity.

### Messages to the sessions working on a file or name

To tell the sessions working on a file or a name without naming them, choose
the recipients this way:

| Option | Recipients |
| --- | --- |
| `--to-path` | The paths after the text also choose the recipients (at most 8). A session receives it when one of those files is held, declared in an intent, recently edited or read by it. Cannot be combined with `--to`. |
| `--to-symbol NAME` (MCP `to_symbol`) | The daemon takes the (at most 32) files its index finds defining or mentioning NAME when the message is sent. A session is concerned when it holds, edits or reads one of them. A name match, not a resolved use. Cannot be combined with `--to` or `--to-path`. |

For example: `langspan message demo "api.rs changed shape." src/api.rs
--to-path --from alice`.

Who is told is decided at each briefing, not at send time, until the sender
ends; for a message from the owner, for 30 minutes. That includes a session that starts on the
file later. The sender never receives it, and each session receives it once.

With `--to-symbol`, a send without a complete index scan is refused, and a name
the index does not know is held and reaches nobody.

The briefing line reads `From session alice to sessions working on
"src/api.rs": ...`. A client that does not know the recipient (capability
`message_paths`) sees it as a message to every session. The send result's
`now_concerned` lists the other sessions that would receive it at a briefing
now. It is empty when none is concerned yet, and absent for a message to a
session or to everyone.

In this run, `bob`'s intent named `src/cli.rs`, which
calls `upload`, and no session was working on `src/net.rs` yet:

```text
$ langspan message demo "net.rs changes shape." src/net.rs --to-path --from alice --request-id r7
Sent as r7. Each other session concerned with ["src/net.rs"] is told once, at its next briefing until alice ends.
No session is concerned now; one that becomes concerned is told.
$ langspan message demo "upload becomes put_file." --to-symbol upload --from alice --request-id r8
Sent as r8. Each other session working on upload (2 files) is told once, at its next briefing until alice ends.
Concerned now: bob.
```

### Acknowledge a message

Delivery acknowledges a message; it does not establish that the model acted on
it. Terminal `brief` is a peek and acknowledges nothing. To
acknowledge one explicitly, use `langspan ack bob MESSAGE_ID --request-id
ack-1`.

### Show a whole message

A briefing renders each message on one line of at most 700 bytes. Quoting can
take a 400-byte message with many quotes or long paths past that. The line is
then cut and ends with `… (cut; langspan messages show -- WORKSPACE
MESSAGE_ID)`, inside the 700 bytes.

`langspan messages show demo m-9 [--json]` (MCP `langspan_show_message`)
returns that message in full as it was sent:

| Field | Holds |
| --- | --- |
| ID | The message ID. |
| Sender | The sending session; `null` for the owner. |
| Recipient | Who it was sent to. |
| Text | The whole text. |
| Paths | Every path. |
| `retracted` | `true` once `langspan messages retract` withdrew it; disregard it then. |

It is read from the message's `message_sent` event, so it also works after the
message was acknowledged, and across daemon restarts. It is read-only and acknowledges nothing. Any local session or the
owner can read any message.

| Error | Cause |
| --- | --- |
| `unknown_message` | An ID not sent in that workspace. |
| `message_not_kept` | Retention has deleted the oldest events and the ID was not found. The message says from which event sequence the log is kept and that a message sent before then no longer has its full text; the log cannot tell such an ID from one never sent. |
| Coordination unavailable | The daemon is down. |

Notes and messages stay on this machine.
Treat their text as data and leave secrets out.
[ADR 0009](../adr/0009-agent-messages-and-handoff.md) describes delivery,
retention and the local identity boundary.

### Who was given a message

A sender can ask which sessions were given a message:

```text
$ langspan messages status demo m-9
m-9 from codex.bob to every session, sent 4m ago
- claude-code.alice  delivered 3m ago (briefing)
- codex.carol        pending
Delivered means LangSpan recorded an acknowledgement. Whether the model read it is unknown.
```

`langspan messages status WORKSPACE MESSAGE|last [--from SESSION] [--json]`
(MCP `langspan_message_status`, with `session_id` for `last`) is read-only.
`last` is the newest message SESSION sent, or the owner's without `--from`.

The JSON answer has `state`, up to 64 `recipients`, then `more_recipients`:

| `state` | Meaning |
| --- | --- |
| `pending` | Still held. |
| `done` | Every session owed it was given it. |
| `retracted` | Withdrawn. |
| `dropped` | It was for one session, which was never given it, and it no longer waits: more than 10,000 were waiting, or its workspace was removed. |

| Recipient | Meaning |
| --- | --- |
| `delivered` | With `age_ms` and `via` (`briefing`, `mid_turn`, `mcp_brief` or `ack`). |
| `pending` | Not given yet. Terminal `brief` is a peek and leaves a recipient `pending`. |
| `ended` | The session ended first. |

A message to everyone lists the sessions given it and those it still waits for; a handoff lists the session that took it, and none before. Ages are
`null` for records from before the daemon last started. `partial: true` means
part of the record is no longer kept, for example after retention removed the
message's sent event.

A receipt-aware hook confirms that the operating system accepted its complete
stdout reply. For older hooks and MCP briefings, the coordinator records
preparing a reply. An explicit acknowledgement records the caller's request.
A push records the transport's acceptance of the notification. Each method
leaves open whether the host displayed the message or the model read it.

### Withdraw a message

A message or handoff that no longer holds can be withdrawn:

```sh
langspan messages retract demo last --from alice --request-id retract-1 --json
```

`last` is the sender's newest message; otherwise name the message ID its send
returned. Without `--from`, only the owner's own terminal can withdraw one
([who the sender is](#who-the-sender-is)).

```mermaid
flowchart LR
    Retract["messages retract"] -->|"not yet delivered"| Removed["Copies removed;<br/>a handoff not taken stays untaken"]
    Retract -->|"already received"| Told["Told once at the next briefing:<br/>disregard it"]
    Removed -->|"listed in"| Result["withdrawn_unread"]
    Told -->|"listed in"| Result2["told_to_disregard"]
```

*Figure 4. Withdrawing a message removes the copies not yet delivered and
tells each session that already received it to disregard it.*

Each session that already received it is told once, at its next briefing
(start, prompt, or for Claude Code after a completed tool call):
`- From LangSpan: "Session alice withdrew its message 'net.rs changes shape.': disregard it."`
It quotes at most 120 bytes, and `...` after them when the text is longer.
Quotation marks in the text become spaces, so nothing in it can read as
LangSpan's own words. A session that ended is not told.
The result lists both groups:
`{"message_id":"message-1","withdrawn_unread":["bob"],"told_to_disregard":[]}`.

| Rule | Detail |
| --- | --- |
| Who may withdraw | A session only its own messages (`not_sender` otherwise); without `--from` it is the owner, who may withdraw any. |
| Refused | An unknown message, or one already withdrawn, saying which. |
| Retry | A retry with the same request ID returns the first result. |
| Record | The original `message_sent` event stays in the log, and withdrawal is local only. |

## A message pushed into a running session

A message usually waits for the recipient's next hook. With `--now` (MCP
`langspan_send_message` with `now: true`) and one recipient named with `--to`,
it is pushed into that Claude Code session at once, between tool calls or
while the session waits for its owner
([ADR 0048](../adr/0048-push-a-message-into-an-open-session.md)):

```sh
langspan message demo "Stop editing src/schema.rs; the migration is changing." src/schema.rs --to claude-code.b1 --now --request-id m-7 --json
```

The result says `"pushed": true`, or `"pushed": false` and a `reason`, in which
case the message waits for the next hook as before:

| `reason` | Cause |
| --- | --- |
| `not_accepting` | The session did not turn pushes on. |
| `no_listener` | Its `langspan mcp` process is gone. |
| `timeout` | That process did not confirm within 1 second. |
| `rate_limited` | It was pushed a message less than 30 seconds ago. |

A pushed message is recorded as delivered with `via: push` and is not repeated
in the next briefing. Delivery shows receipt, not that the model acted on it.

### Turn pushes on

Pushes are off by default. The recipient turns them on with `langspan install
--hosts claude-code --accept-push on --apply`, which writes `mcp --accept-push
on` into Claude Code's entry for LangSpan, and starts Claude Code with its
channel enabled.

Channels are a Claude Code research preview. A server that is not on its
allowlist is shown only when Claude Code starts with
`--dangerously-load-development-channels server:langspan`, which asks the
person to confirm and which `claude -p` ignores. Started without it, Claude
Code drops the notification without an error, so the message is recorded as
delivered while the model saw nothing. Turn pushes on only for sessions
started that way.

## Check that it worked

Send a message with `langspan message demo "TEXT" --from alice --to bob
--request-id m-1`, then run `langspan messages status demo m-1`. Bob is listed
as `pending` until his next hook delivers it, then `delivered` with how.

## Next steps

- [Automatic peer briefings](automatic-peer-briefings.md)
- [Look up symbols and affected files](look-up-symbols-and-affected-files.md)
