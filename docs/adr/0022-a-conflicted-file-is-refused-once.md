# ADR 0022: A file in conflict is refused at most once

**Status:** Implementation decision, recorded 25 November 2026. The behavior
shipped earlier and was described only in a planning note; the capability
review of 25 November 2026 asked for this record (row B15).

## Context

During a merge, rebase, cherry-pick or stash pop that stops on a conflict,
Git writes conflict markers into the file. The observer marks such an entry
as `conflicted` when the index has it unmerged (`src/git/observer.rs`). A session
that read the file before the merge recorded a version that is no longer on
disk.

One possible rule is never to hold a file with an unresolved conflict. Under
LangSpan's source-version rule
([ADR 0005](0005-source-versions-and-stale-writes.md)), an edit whose file
differs from the session's recorded version is refused once with
`stale_base`.

## Decision

A file in conflict gets no special exemption. The ordinary rule applies, and
it already bounds the cost:

- A session with no earlier read of the file is admitted, unless the write
  replaces the whole file: `admit_tool` marks such paths in `whole_file`, and
  one that is on disk with no recorded version is refused once as
  `stale_base` naming its current version, whoever else wrote it. The retry
  is admitted. A path that does not exist is unaffected, and a call without
  the field behaves as before. Edits and other writes are held up by nothing.
- A session that read the file before the conflict is refused once, with
  `stale_base` naming the file. The refusal is what makes it read the markers
  it has to resolve, instead of writing over them from its old copy.
- Its next write is admitted, whatever it contains, and so is every write
  after it.

So a conflicted file is refused at most once per session that holds an older
read, and never for a session without one.

**Amended 4 December 2026.** A stale write gets one refusal for that version. The
refusal asks the session to read the markers and records the current version. A
retry can proceed without an observed read. The first whole-file replacement of an
existing file with no recorded version also gets one refusal. Revisit if a host
can require a fresh read while preserving recovery for hosts without read events.
[ADR 0005](0005-source-versions-and-stale-writes.md)

**Amended 16 December 2026 (#1636).** That first refusal now needs a change.
The hook keeps the `HEAD` a session started from, taken once when any hook
event of any host first registers it; if that fails, the session keeps no
start, and a later event does not take one; a start is kept for the
session's lifetime. With it the hook keeps the version of each path
`git status` lists as changed then (no filter program runs), and such a file
is compared with that version instead of the commit, so a peer's record
lost to a commit or pruning can turn a named refusal into an outside change
but never into an admission. A whole-file replacement of a
file it never read is admitted when the file on disk is as it was at the
start, or for a path unchanged then, as it was in that
commit, as Git itself would store it (line endings converted only where its
attributes convert them, without running any filter program), unless a
peer's edit journaled after the start left it so, as when a file dirty at
the start is written back. Otherwise, including a file absent from that
commit, it is refused once, naming the peer whose edit, journaled on this
machine after the start, left the version on disk, or as differing from that
commit outside any reported edit. The journal keeps each file's latest
reported edit after a commit takes its lines, so `langspan commit --mine`
does not hide the peer. Without a kept start, for a filtered file, or
when a peer's edit before the start left the version that was on disk at the
start, the refusal stays as
before. Agents often read with a shell command, which records no version, and
the old refusal held their first real write back for nothing.

## Consequences

- An agent may lose one turn to the refusal. In exchange it does not resolve
  a conflict from a copy that has no markers.
- Tests: `a_file_in_conflict_is_refused_at_most_once_and_never_without_an_earlier_read`
  and `a_merge_conflict_is_scanned_and_an_edit_from_an_old_read_is_refused_once`
  (`tests/repository_shapes.rs`), with real Git merges.
- Not observed on a real host yet.
- This is a deliberate design choice; row B15 of the
  [roadmap](../roadmap.md) points here.
