# ADR 0015: Mixed versions: what an older or newer build must still read

**Status:** Implementation decision, 24 November 2026. The principle: a hook
or server of another version keeps working with what it can read.

## Context

Two places read data that another build of LangSpan wrote:

- **The store.** A coordinator restarted on a new build replays the event log
  written by the old one. `recover` failed closed on any event or receipt it
  could not parse, so one unreadable receipt stopped the coordinator from
  starting at all. That happened once already: a receipt written before a
  field became required (fixed by giving the field a default).
- **Teammates' publications.** A teammate may run a newer build. The received
  `state.json` was parsed with `deny_unknown_fields`, so a newer peer that
  added any field was silently not heard by every older one.

## Decision

**Events stay fail-closed.** Events are the state; replaying around one that
does not parse would build a state that never existed. A store whose events do
not all parse does not open, and says which sequence failed. When the store
records a newer build than this one, it names that build in one line instead
([ADR 0038](0038-store-rollback.md)).

**Receipts that do not parse are skipped.** A receipt only answers a retry of
its own request. One this build cannot read is counted once the coordinator
answers, on a thread of its own (until 23 December 2026 at open, which read every
receipt first: 15 s for one store of 4.5 million), logged once to stderr (`receipts_unreadable`, with the count), and otherwise left as it is. The
dashboard's denial search skips such receipts. Test:
`a_receipt_this_build_cannot_read_is_skipped_and_only_its_request_is_settled`
(`tests/store.rs`), which failed before the change (the store did not open).

**A retry of an unreadable receipt's request is settled, never run again
(issue #1352, 9 December 2026).** Until then such a retry was answered
`receipt_unreadable` and told to send the operation with a new request ID.
The request had already taken effect, so following that ran a message or a
push turn twice. A receipt is committed in the same SQLite transaction as the
events its decision appended, so a receipt row means the decision and all its
effects are stored, and no row means none are. Each receipt of a request the
core decides now also keeps the sequence its events follow, their count, the
time it was decided at, and the command as the daemon prepared it when that
differs from the command sent. A store written before these columns gets them
when it opens; its older receipts hold nulls. When the outcome cannot be
read, the coordinator rebuilds the state just before the request from the
newest snapshot and the events after it, and decides the request again at
its recorded time. If that decision gives exactly the events the log holds
for the request, and it appended at least one, its outcome is the answer,
marked replayed. Otherwise the retry is refused with `receipt_unreadable`:
the request is not run again, and the client is told to check its effect in
the current state before sending the operation again. That covers a receipt
written before the columns, a confirmed message output (the store decides
it, not the core), one whose command cannot be read, and one whose request
appended no events (a refusal or a no-op: matching no events cannot tell it
apart from another decision). It also covers one decided in a form that does
not read back whole from JSON, which is not stored: a verified workspace
registration or move, or a resumed session whose exited process only the
daemon attests. And it covers one whose events a compaction removed, and one
this build decides differently, for example one a newer build wrote.
Receipts are never read leniently to get an answer. The crash windows:

- Before the transaction commits, nothing of the request is stored, and a
  retry runs it once.
- After it commits, the receipt and its events are both stored, and a retry
  is answered from the receipt, or settled as above when it cannot be read.
- A receipt is never stored apart from its request's events, so there is no
  torn write between them. A corrupt page the store reads when it opens
  stops it opening; a corrupt page elsewhere fails the retry with a store
  error, which never repeats an effect. Only damaged bytes inside an intact page reach a retry: in a receipt the
  retry is settled as above; in an event the store does not open.

Tests (`tests/store.rs`):
`a_retry_after_an_unreadable_receipt_does_not_repeat_an_effect_that_happened`
(a message and a push turn, which ran twice before the change),
`a_retry_the_log_cannot_settle_is_refused_without_running_again`,
`an_unreadable_receipt_of_a_prepared_request_is_settled_in_its_prepared_form`,
`a_no_effect_request_with_an_unreadable_receipt_is_refused_not_replayed`,
`a_prepared_form_that_does_not_read_back_whole_is_not_stored_and_its_retry_is_refused`
and `a_retry_whose_events_a_compaction_removed_is_refused`.

**Golden stores.** `tests/fixtures/store-0.1.0/` holds the two coordinators'
state files from a run of `scripts/demo-two-developers.sh` on release 0.1.0
(compacted with `VACUUM INTO`): 115 events of 27 types and 177 receipts,
including publication, checks, landing and push-turn events. Every later build
must open them (`stores_written_by_earlier_releases_still_open`). Renaming the
`turn_renewed` event made that test fail. A release that changes the event
format adds a directory of its own stores; earlier ones are never replaced.
Every release from 0.53.0, the oldest whose stores this build opens, has one.
Of the earlier releases only eight are kept (`KEPT_BEFORE_FLOOR`,
`tests/golden_stores.rs`): an upgraded store still holds events they wrote,
and these cover every event shape, status word and table layout in the others,
which were removed on 23 December 2026. Each was made
by `scripts/golden-stores.sh VERSION`, which builds `langspan` from tag
`vVERSION` with its lockfile and runs that tag's own demonstration with it.
`every_release_has_a_golden_store_directory` fails for a changelog version
from 0.53.0 up to and including the current one, or a kept earlier one,
without a directory; the release
workflow adds it to the release pull request
([ADR 0058](0058-a-release-pull-request-carries-its-fixtures.md)).
Event types the demonstration does not produce (for example `scan_failed`,
`message_sent`, `checkout_changed`) are not covered by these fixtures.
Each store's events, folded by the core's `apply`, must also give the state
committed beside it, `<store>.state.json`
(`every_golden_store_replays_to_its_committed_state`, `tests/golden_stores.rs`).
A synthetic log in the core's suite applies every event type
(`crates/langspan-core/tests/replay.rs`, issue #317).

**Peers' publications ignore fields this build does not know.** The receiving
side parses into its own structures without `deny_unknown_fields` and keeps
only the fields it knows. Everything else holds as before: at most 16 KiB read
from the blob before parsing, the payload version must be 1, the publication
must name the participant its ref names, and the core validates every value it
keeps (names, sizes, paths, branch names) in `ObserveRemote`. A change that
removes or redefines a field bumps the payload version, which an older build
does not read. What this build writes is unchanged, and the internal protocol
and the event store keep rejecting unknown fields. Test:
`a_teammates_publication_with_fields_this_build_does_not_know_is_still_shown`
(`tests/remote.rs`): a publication with extra fields at three levels is
received and briefed; one over 16 KiB and one with a 33-byte host name are
not. It failed before the change.

A repository's `.langspan/land.json` also ignores keys this build does not know, with a warning, and refuses a file whose `requires` names a later release ([ADR 0054](0054-landing-gate-declared-in-the-repository.md), issue #1202).

**Clients read responses tolerantly (issue #332, 27 November 2026).** This
changes the rule above that the internal protocol rejects unknown fields,
for responses only. From this build on, a client ignores the fields it does
not know in a response, in its outcome and in the 43 objects of the core's
`lib.rs` that only responses carry (a briefing, a recap, the graph and
impact reads, and the like), and names `tolerant_responses` to say so
([ADR 0037](0037-protocol-capabilities.md)). The response objects of the
core's other modules followed (issue #414): the dashboard, a report,
`today`, a count, a definition's history, a recall, the workspace list, a
write check, the recent changes a briefing carries, the status line, a
policy row, a trail as listed, a flaky test and a `status --all` record.
No wire-only mirror type is added: those core types simply no longer carry
`deny_unknown_fields`. What stays strict:

- requests, which the daemon reads, and every object a request carries;
- events, which the store replays (above), and every object an event or the
  derived state carries, including in a response, since the same types are
  stored. A response holding one of them with a field this build lacks still
  fails to read.

Tests (`crates/langspan-core/tests/tolerant_responses.rs`): every response
vector, with a field added to each of its objects in turn, still reads, except
at the places its list of stored objects names; a type made strict or tolerant
without changing that list fails it. Every request and event vector rejects a
field added at any level.

When an addition needs what:

- A field added to a response-only object needs no version and no capability
  of its own. A client without `tolerant_responses` (every release up to
  0.5.1) is strict, so the daemon leaves the field out for it, in the one
  place `encode_with` shapes such clients' answers.
- A field added to an object that is stored or sent in a request, a new event
  type, and a request a daemon must understand each still add a capability.
- The version changes only when a field is removed or changes meaning, or a
  capability is withdrawn. A request that needs something an older daemon
  cannot do is a capability checked before it is sent (`fits_with`), not a
  version.
- Versions 3 to 10 stay frozen: their shapes come from the capability table,
  and no function per version (`protocol_N_shape`) is added again. A test
  checks for one.

An event this build cannot read in a page is kept as an opaque event
(issue #413): its type name and sequence, without its fields (events have no
time field in common). The client's reader of a page's events, not the
store's, makes it: a type it lacks, or a known type with a field it lacks,
becomes `Event::Opaque`, so every event the daemon sent arrives and is
counted, and `langspan events` shows an unknown type rather than a gap. The
store reads `Event` strictly and never reads or replays an opaque one
(`apply` refuses it), so a log from a newer build is still refused. The
capability is `opaque_events`: a daemon sends every event to a client that
names it, and withholds, as before, from one that does not, so frozen
releases keep the withholding of ADR 0037. The fields of an opaque event
stay out of reach until the client upgrades; reading them as a JSON value
is not built.

## Consequences

- A coordinator restarted on another build starts whatever its receipts hold;
  a retry of an unreadable receipt's request is answered from the event log
  when the log gives its answer again, and refused otherwise.
- Receipts are larger by four columns. Settling one replays the log from
  the newest snapshot, which is slow only on that rare path.
- A field a newer peer adds is invisible to an older one until it upgrades.
- On the internal protocol, a client and daemon of different builds agree
  on named capabilities, not one version per feature
  ([ADR 0037](0037-protocol-capabilities.md)).
- A field a later daemon adds to a response-only object is invisible to this
  client, not an error. One it adds to a stored type still needs a
  capability, until those readers are tolerant too.
- The golden stores are binary SQLite files in the repository, 188 KiB for
  0.1.0 and 2.4 MiB through 0.8.0, about 280 KiB more for each release;
  they hold temporary demo paths and no personal data.
