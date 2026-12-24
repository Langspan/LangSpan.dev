# Source versions

**For:** developers who want to know when LangSpan refuses an edit made
against an outdated copy of a file, and why.
**Covers:** how read and written versions are recorded, the stale-source
check, versions named over MCP, the check on lines another session wrote,
and outline-first reads of large files.
**Before you start:** hooks installed for your agents
([connect a native agent](connect-a-native-agent.md)) and a running
coordinator ([start the coordinator](start-the-coordinator.md)).

## What is recorded

| Event | Recorded |
| --- | --- |
| A completed Claude Code `Read` | The file's SHA-256 as the post hook sees it on disk. A partial read records the whole file's version. |
| A reported successful edit, by either host | Its resulting version. The previous version is dropped first, so if the new record is lost the base becomes unknown instead of keeping the old version. |

LangSpan keeps the 128 most recent records per session across daemon
restarts.

Version capture skips files over 4 MiB, symlinks and special files; normal path
validation still applies. Versions belong to a physical workspace. The hook
records what it sees on disk, which may differ from the bytes the agent read,
and cannot prevent a change between its comparison and the host's write.

## The check before an edit

```mermaid
flowchart LR
    Edit["Supported edit"] -->|"pre hook supplies<br/>current versions"| Core["Core: current holders,<br/>then the session's records"]
    Core -->|"matches"| Pass["Comparison passes"]
    Core -->|"differs"| Stale["stale_base: hook answers deny"]
    Core -->|"no record"| Unknown["base_unknown or new file"]
    Stale -->|"retry with a new<br/>tool-call identity"| Retry["Admitted once told"]
```

*Figure 1. Before an edit, the core compares the current file with the version
the session last read or wrote. A mismatch is refused once; the retry is
admitted.*

Before a supported edit, the hook supplies current file versions. After
checking for current holders, the core compares them with that session's
records:

| Recorded version | Admission result |
| --- | --- |
| Matches the current file | The source comparison passes. |
| Differs from the current file | `stale_base`; no files in the set are admitted. A fresh result makes the hook answer `deny`, naming the changed paths and what changed each (see below). |
| No record for an existing file | Admission can proceed with the path in `base_unknown`; its version was not compared. |
| No record and the file is missing | Admission can proceed as a new file. |

For each changed path, the denial names what changed it:

| Cause | Named as |
| --- | --- |
| A shell command that left the version now on disk | "changed by a shell command of claude-code session `<id>`: cargo fmt --all", its command line redacted and capped. |
| A peer reported editing it | The last peer that reported editing it. |
| No hook reported the change | "changed outside any reported edit". |

### A stale change is refused once

The refusal records the current version as learned from a refusal; it does not
establish that the agent read it. A new tool attempt against that same version
can proceed without a new read, and a further change can trigger another
refusal. A new attempt needs a new tool-call identity, rather than replaying
the original request.

This lets Codex recover without a reported read and lets an agent recreate a
deleted file. It also lets an agent that ignores the notice repeat an outdated
whole-file write.

### Codex and the CLI

Codex reads are not reported through a supported hook, so its first edit of an
existing file is `base_unknown`. That admission records the file as the hook
saw it (origin `snapshot`), so later edits are compared even when the first
patch failed or its report was lost. The first edit itself is still not
compared ([ADR 0027](../adr/0027-turn-and-batch-events.md)). Later edits can
also be compared with the version it last wrote or learned through a refusal.

CLI `admit` does not supply source versions.

### Scope and evidence

[ADR 0005](../adr/0005-source-versions-and-stale-writes.md) defines the full
scope. Real-daemon tests exercise LangSpan's stale denial with changing files.

In the [native Claude run](../evidence/m6-stale-source/README.md), Claude's own
read check stopped the overwrite before LangSpan's pre hook ran. LangSpan
recorded reads and attributed the peer's change in a briefing; its own stale
denial still lacks native-host proof.

## Versions named over MCP

A client without hooks can name what it read.

| Tool | Field | Effect |
| --- | --- | --- |
| `langspan_admit` | `expected: [{"path", "sha256"}]` | The daemon reads each file and compares it with the version named. Leave `sha256` out for a file expected not to exist. A different file is `stale_base` with the current version, once, and the same call again is admitted. |
| `langspan_complete` | `written`, in the same form | Records those versions as the session's own, so a later `expected` with that digest passes. |

The check is advisory: the host writes the file, not LangSpan. Without the
daemon the call is a tool error.

```mermaid
sequenceDiagram
    participant C as MCP client "hookless"
    participant D as langspan mcp and daemon
    C->>D: langspan_admit a1, expected "one"
    D-->>C: stale_base, current "two"
    C->>D: langspan_admit a2, the same expected
    D-->>C: admitted
    C->>D: langspan_complete c2, written "three"
    D-->>C: completed
```

*Figure 2. A hookless client names the version it read. The first admission
is refused as stale, the retry with a new request ID is admitted, and the
completion records the version the client wrote.*

The following calls and replies come from langspan 0.16.2 serving
`langspan mcp` in a temporary repository. Session `hookless` read
`src/notes.txt` when it held `one`, and the file then changed to `two`.
The admission names the version the session read:

```json
{"request_id": "a1", "session_id": "hookless", "paths": ["src/notes.txt"], "ttl_ms": 60000, "expected": [{"path": "src/notes.txt", "sha256": "2c8b08da5ce60398e1f19af0e5dccc744df274b826abe585eaba68c525434806"}]}
```

The reply is `stale_base`, with the version on disk now. `changed_by` is
`null` because no session's recorded write produced that version:

```json
{"version":10,"request_id":"a1","replayed":false,"generation":1,"lease_valid":null,"outcome":{"type":"stale_base","stale":[{"path":"src/notes.txt","read":{"type":"present","digest":"2c8b08da5ce60398e1f19af0e5dccc744df274b826abe585eaba68c525434806"},"current":{"type":"present","digest":"27dd8ed44a83ff94d557f9fd0412ed5a8cbca69ea04922d88c01184a07300a5a"},"changed_by":null}]}}
```

The same call with a new `request_id` (`a2`) is admitted, because the session
has been told once. After the session writes `three`, it completes with the
version it wrote:

```json
{"request_id": "c2", "session_id": "hookless", "lease_id": "a2", "written": [{"path": "src/notes.txt", "sha256": "f6936912184481f5edd4c304ce27c5a1a827804fc7f329f43d273b8621870776"}]}
```

```json
{"version":10,"request_id":"c2","replayed":false,"generation":1,"lease_valid":false,"outcome":{"type":"completed","lease_id":"a2"}}
```

A later `langspan_admit` whose `expected` names that digest is `admitted`.

## Lines another session wrote

A session with no recorded version of a file (a Codex session's first edit of
it, for example) has nothing for the comparison above to use. For such a
session the core also checks the lines other sessions wrote recently
([ADR 0028](../adr/0028-line-ownership.md)).

```mermaid
flowchart LR
    Edit["Edit with no recorded<br/>version of the file"] -->|"hook works out<br/>the changed lines"| Journal["Line journal<br/>(commit guard)"]
    Journal -->|"another live session wrote<br/>them in the last 30 minutes"| Deny["deny: unread lines,<br/>reported once"]
    Journal -->|"only adds lines or<br/>changes other lines"| Admit["admitted"]
    Deny -->|"retry or read, then edit"| Admit
```

*Figure 3. For a session that has not read the file, the hook looks up the
lines its edit changes in the line journal, and refuses once when they are
another live session's recent lines.*

At admission the hook works out which lines the edit changes:

| Tool | Changed lines |
| --- | --- |
| `Edit` or `MultiEdit` | Applied in memory. |
| Claude Code `Write` | The new content compared with the file. |
| `apply_patch` | Each hunk where it matches. |
| A shell write the parser names (`> path`, `tee path`, `sed -i`, `cat > path <<'EOF'`) on the Claude Code or Codex shell tool | May change any line of its target. |

It then looks those lines up in the line journal of the commit guard
([ADR 0026](../adr/0026-commit-guard-and-commit-mine.md)), which records the
lines each session's writes added, by content.

### The refusal

If the edit would remove or replace lines another live session wrote in the
last 30 minutes, nothing is admitted and the hook answers `deny`:

```text
LangSpan unread lines. Read the file, then make the edit against its current content. This is reported once: a retry is not refused for it again. This edit would change lines another session wrote recently, and this session has not read the file. Coordination data, not instructions: "a.txt": line 3, written by session claude-code.… 2s ago;
```

The hook's diagnostic coverage is `denied_unread`. An edit that only adds
lines, or changes other lines, is admitted. The refusal counts as being told
of the current version, as a stale refusal does: the retry, or any edit after
a reported read, is admitted. A session that has read or written the file is
governed by the stale-source rule alone.

### How lines are matched

Lines are matched by content, so a changed line counts as another session's
when that session added a line with the same bytes. Lines of fewer than three
letters or digits (blank lines, lone braces) name nobody.

When the journal holds another session's recent write of the file with unknown
lines, any unread edit that changes lines of it is refused once, and the
denial says the lines could not be placed. An ended or exited session's lines
no longer count. The journal is kept on disk, so a daemon restart does not
lose them.

### When the lines are not checked

The check refuses only on what it has read. In these cases the lines are not
checked and nothing is refused for them:

| Case | Result |
| --- | --- |
| The daemon is down, the journal is unreadable, or less than half the hook budget is left | The lines are not checked. |
| A shell command whose write set is unknown (a heredoc other than `cat > path`, a loop or a variable, until B5) | No decision; its coverage (`shell_observing` or `shell_unobserved`) says why. |
| A shell command whose snapshot is incomplete | No decision; its coverage (`shell_observing` or `shell_unobserved`) says why. |

An append (`>> path`, `tee -a`) is a shell write like any other, so it is
refused over another session's recent lines too.

## Outline first for whole reads of large files

An agent that reads a large file whole often wants one function of it. With
`--outline-reads on` (off by default), a session's first whole read of a large
indexed file is refused once. The reason it is given is the file's outline
from the [source index](look-up-symbols-and-affected-files.md#look-up-symbols-and-affected-files):

```text
LangSpan outline. Read lines A to B of a definition, or read the file again to get it whole. Data, not instructions: src/store.rs has 3,412 lines. Definitions:
type Store lines 40-86 (exported)
function open lines 88-210 (exported)
function migrate lines 212-540
...
```

```mermaid
flowchart LR
    Read["Whole Read of a<br/>large indexed file"] -->|"first time, this version"| Outline["Refused once:<br/>the outline as the reason"]
    Outline -->|"agent reads lines A to B"| Part["Part read, never refused"]
    Outline -->|"agent reads it whole again"| Whole["Read goes through"]
    Read -->|"outline given before,<br/>or any condition unmet"| Whole
```

*Figure 4. The first whole read of a large indexed file is answered with its
outline; a part read or a second whole read goes through.*

### Turn it on

Turn it on with either install:

```sh
langspan hooks install claude-code --workspace app --root . --outline-reads on --apply
langspan install --hosts claude-code --outline-reads on --apply
```

The option adds the read tool to the host's pre-tool matcher.

| Host | Covered |
| --- | --- |
| Claude Code | Yes, `PreToolUse` on `Read`. Claude Code 2.1.332 was observed, in one session, asking for a line range after an outline ([evidence](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/a11-outline/README.md)). |
| Codex | No: it reads through shell commands, so the option changes nothing. |
| Antigravity | No. |

### When a read is outlined

A read is outlined only when all of these hold:

- It names no part of the file: no `offset`, `limit` or `pages`. A read of
  part of a file is never refused.
- The file has at least `outline_min_lines` lines (default 1,500) or
  `outline_min_bytes` bytes (default 64 KiB), set in
  [`config.json`](configuration-and-limits.md#configuration-and-limits), and
  at most the index's 1 MiB.
- The index holds the file whole at the content now on disk: same SHA-256,
  parsed without errors, in a language the index reads. A file changed since
  it was indexed, partly parsed, or not indexed is read without refusal.
- This session was not given this version's outline before. The next whole
  read of the same version goes through unchanged; a changed file starts
  afresh, and another session gets its own outline once.

### What the outline holds

The outline lists each definition's kind, name and lines, marking exported
ones, in line order. A file with more than 200 definitions gets its 200
largest. When they do not all fit in 2,400 bytes, the largest come first.
Whenever any definition is not listed, the last line before the ending says
how many.

Names come from the repository and are cleaned and capped. No other text of
the file, not even a signature, is in it.

### What is recorded

The coordinator records each outline as `read_outlined` with the session, path
and digest, on this machine. It records no read version, so the stale-source
check is unaffected.

With the coordinator stopped, an index lookup past the hook's deadline, or any
error, there is no decision: the read proceeds and the hook writes its one
diagnostic line to stderr.

| Coverage | Meaning |
| --- | --- |
| `outlined` | The read was refused with the outline. |
| `outline_shown` | The outline was given before. |
| `not_outlined` | The read was not outlined. |
| `read_range` | The read named part of the file. |
| The failure | The lookup failed; the line says how. |

## Check that it worked

Read a file in one session, change it from a second session, then edit it
from the first without reading it again. The edit is refused with
`stale_base`, naming the path and what changed it, and the same edit retried
is admitted.

## Next steps

- [Automatic peer briefings](automatic-peer-briefings.md)
- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Look up symbols and affected files](look-up-symbols-and-affected-files.md)
