# ADR 0067: Block a write to a direct dependent of a held exported symbol

**Status:** Withdrawn (23 December 2026). Accepted on 13 December 2026 as a
partial replacement of [ADR 0029](0029-break-alerts-at-write-time.md), whose
rule that a write is never refused for a break stands again.

## Why it was withdrawn

No client could trigger it. The block needs a holder that names the symbol it
changes in the `keys` of its admission. The hook sends an empty list, and the
MCP tools, the CLI and WCP send admissions that have no such field. The store
of the machine LangSpan is developed on held 4,530,835 answered requests on
23 December 2026: 5,091 were tool admissions, none of them named a symbol, and
none was refused with `semantic_conflict`. The code, its outcome, its
capability `semantic_status` and the index columns only it read were removed.

What protects this case is unchanged and tested:

- An edit that overlaps another session's lines, symbol or file is refused
  while that session holds them.
- A rename or removal of an exported name that another worktree's uncommitted
  files use is held once.
- A session whose write touches a file that uses a changed signature is held
  once with the change, and admitted when it tries again.

So a dependent is told, not blocked.

**An idea for later.** Feed the block from what the hook already knows of the
edit, and only if an experiment shows that a notice alone is not enough.
The hook would hand over the path, the symbol and the kind of change, found by
comparing the declaration before and after the edit.
Each write would cost a parse of the old and the new text, and each admission
up to 50 ms of questions to the index.

The record below is the decision as it was made.

## Context

ADR 0029 decided that LangSpan tells a session about a break at its write
and never refuses the write for it: "a name match is not proof, and the
write may be the fix". The interface hold (issue #881,
`interface_hold` in `crates/langspan-core/src/notices/delivery.rs`) and the
rename hold (issue #213) relaxed that only a little. Each refuses a write
once, and only so the session is told; the retry goes through.

That leaves a gap between two agents in different files. Session A claims
or changes an exported symbol, such as a public type in `langspan-core`.
Session B keeps editing a file that imports and uses it. No file overlaps,
so literal locks admit both. B is told once, may ignore the alert, and the
two changes meet at integration as a broken build.

The owner decided on 13 December 2026 that this case is a hard block from
day one, with no advisory phase first, because "warnings agents can ignore
fail the same way prose rules do". An alert that the model can ignore is a
prose rule.

The source graph (ADR 0008, [ADR 0042](0042-semantic-layer.md)) records
references and calls by name only, and imports as raw text that is resolved
when asked. Rust `pub(crate)` is stored as exported today. A block keyed on
a bare name would refuse writes that use a different `Active`, `Conflict` or
`Failed`. So the block needs a stricter test than the alerts use.

## Decision

**What is blocked.** A write by session B is refused while all of these
hold:

1. Session A is active and holds a claim on, or has changed, a symbol that
   is exported from its module.
2. The file B writes is a direct (1-hop) dependent of that module: its
   imports resolve to the holder's file or module.
3. The file B writes references or calls the exported symbol by name.

The refusal lasts until A releases the claim, hands it off
([ADR 0009](0009-agent-messages-and-handoff.md)) or its session ends. It is
not refused once and then admitted, as the interface hold is.

**Precision first.** When a condition can't be shown, the write is not
blocked.

- *Exported* means visible outside its crate or package. In Rust only a bare
  `pub` counts. `pub(crate)`, `pub(super)` and `pub(in path)` are internal.
  The graph stores the narrower visibility next to the current flag, by
  adding a column in place without a schema version bump.
- A change to a private item, or to the body of an exported item that
  leaves its signature as it was, never blocks.
- A dependent two or more hops away never blocks.
- An import that doesn't resolve to the holder's file or module never
  blocks, even when a name matches.
- B's own claims and writes never block B.

**A cold graph.** Until the first indexing pass of the workspace's current
registration has committed, no import
can be resolved, so nothing is blocked semantically. Literal scope locks
(file, directory, glob) still apply as before. Status and the refusal
report `semantic_status: "cold"` so that agents and the terminal view can
say that semantic blocking is off for now, not that it found nothing. Once
that pass has committed, the status is `"warm"`. A refusal also reports
`"cold"` when one of its questions to the graph failed or ran out of time.

**No human approval path.** A blocked agent backs off, works on something
else, or waits. It resumes on its own when the holder releases or hands
off. The hook's existing wait for a holder (policy `wait`,
[ADR 0036](0036-coordination-policies.md), `wait_for_holders`) is reused
for this refusal. Nobody is asked to approve or override it.

**Where the rule lives.** The decision is made in `langspan-core`'s pure
admission. Core has no graph dependency. The daemon answers its questions
(is this symbol exported from this module, does this file use it) from the
graph database, one file at a time and only when another session holds a
claim. The check stays within the refusal latency cap. Until 23 December
2026 the daemon instead kept an in-memory index per workspace, loaded in full
at every start; see "Daemon integration".

**The outcome and the error code.** Core answers with a new string-coded
outcome, `semantic_conflict`. Its data names the holder session, the
symbol, the edge (`relation`, `symbol`, `hops: 1`), the requested scope,
the holder's scope and `retry_after_ms`, with a plain-English summary. The
numeric code `-32005` (`SEMANTIC_CONFLICT`) is used only in the JSON-RPC
and MCP layer, next to `-32001` (`LEASE_CONFLICT`) for literal locks. Core
uses no `-320xx` codes. The outcome is additive. It ships with a new
decision vector file, and existing vectors and the protocol version's
meaning stay as they are ([ADR 0037](0037-protocol-capabilities.md)).

A lease held for a host permission prompt uses the default wait interval
for `retry_after_ms` because the prompt can outlast the lease deadline.
Other leases use their remaining time capped at the maximum wait interval.

**Relation to the interface hold and the rename hold.**

- The semantic block extends the interface hold rather than adding a
  parallel path. The interface hold stays as it is for what this block
  leaves out: a dependent found by name only, a session not yet told, and
  changes that ADR 0029 alerts on. It still refuses once and then admits.
- When a write meets both, the semantic block wins: being told doesn't
  admit it.
- The rename hold stays a once-per-session, file and name hold that
  suggests a forwarding alias. A rename or removal of an exported symbol
  that meets the three conditions above is blocked until release like any
  other change to it.

**Advertised.** A coordinator that builds this advertises
`conflicts.semantic { maxHops: 1, mode: "block" }`. Literal scope locks
stay required for every coordinator. A coordinator without semantic
conflicts advertises nothing and still meets the protocol.

**Tests before it is switched on.** Red-first unit, property and
deterministic simulation tests show that:

1. a private or body-only change never blocks a caller;
2. a claim on, or a change to, an exported symbol always blocks a resolved
   1-hop caller with `semantic_conflict`;
3. a release or handoff unblocks at once;
4. a cold graph falls back to literal locks and reports `"cold"`.

## Daemon integration

Admission reads the graph database through its own read-only connection. Each
question is one short transaction over the rows of the files it names, checked
against the workspace's current registration, so its cost does not grow with
the repository or the number of worktrees. While a pass is still to parse a
file, the version before it stays the evidence, so a held file's edit does not
lift its block in between. A version the pass could not read is none.

A question that fails is asked once more on a new connection, then logged
(`semantic_question_failed`) and left unanswered, which blocks nothing. All
questions of one admission share 50 ms; those left over are unanswered too. A
symbol whose question fails when its claim is granted counts as exported, and
the block asks again before it refuses anyone. Status reports the temperature for each workspace. A conflict
receipt carries the temperature at the original decision. The dashboard
lists recent semantic refusals in `semantic_conflicts`, apart from literal
conflicts, each with its symbol, edge, holder scope, requested scope and
retry delay, only while a live lease granted before the refusal still
claims that symbol. A later lease on the same symbol does not revive it.
The daemon filters the whole denial window before it fills the page and
keeps the newest live refusal per requester. The state summary counts those
requesters as waiting, so the status line, the terminal header and the
daemon agree. The terminal Map draws each one as its own edge. Clients request these
fields with the `semantic_status` capability.

A successful keyed symbol admission supplies holder evidence. The daemon
matches the file's base digest to the locally parsed symbol row. A named
symbol replacement claims the symbol. Signature changes, renames and
removals qualify, and body edits do not. Imported and older symbol rows
have unknown narrow visibility until a local parse. A daemon restart
invalidates leases; the graph is read only when an admission asks.
The production daemon enforces this rule by default and advertises
`conflicts.semantic` at initialization. The `Holders` poll uses the same facts as
the refusal, so the hook's wait sees the semantic holder and resumes on
release or handoff.

The in-memory index this replaced read every file of every registered
worktree after a start, in one transaction per worktree. With 12 worktrees
those transactions were open for 10 to 18 s in all, and the indexer's log
checkpoint found the log busy meanwhile. It also left out files over 16 MiB
of names per root, which are now evidence like any other, and it was cold
after every start until it had loaded. Now an index left behind by changes made
while the daemon was stopped is evidence from the start: until the first pass
has parsed a changed file, the version before it counts and can hold a write.

## Consequences

- An agent can be refused a write that ADR 0029 would only have warned
  about. The refusal names the holder and the symbol, gives a retry time,
  and clears on release, so the agent can wait or switch tasks without a
  person.
- Recall is lower by design. A dependent the graph can't resolve, a
  dependent two hops away and a language the indexer doesn't read are not
  blocked. The interface hold and ADR 0029's alerts still cover them.
- A long-held claim on a widely imported type stalls its importers. Claims
  are leases and expire, and the terminal view shows who waits on whom.
- The same 1-hop subgraph is meant to drive the covered-tree invalidation
  of gate receipts. That change touches the landing gate and is decided
  separately.

## Revisit

Revisit if measured false blocks show that the import test is too loose,
or if missed breaks between agents show that two hops are needed. Either
change is a new record that supersedes this one.
