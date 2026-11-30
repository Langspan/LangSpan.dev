# Invariants

Coordination is correct only while these rules hold. Most were never written
down: the code relies on them without saying so. Each row names where the rule
is relied on and how it is established:

- **Proven** by a property test over generated operation sequences, or by an
  exhaustive check of every case up to a bound. The test is named.
- **Refuted**: a counterexample was found. The row names the bug filed with
  its reproducer.
- **Open**: found and relied on, not yet checked by a test that would catch a
  violation.

The property tests of the core run 256 generated sequences per invariant on
every `cargo nextest run`; a failing case is saved under
`crates/langspan-core/proptest-regressions/` and replayed first afterward.

## The core: decide and apply

`decide` turns a command into events against the current state; `apply` folds
an event into the state. The store calls `expiry_events` and applies what it
returns before it decides each command, then appends and applies the
command's events.

| ID | Invariant | Relied on | Status |
| --- | --- | --- | --- |
| C1 | `apply` accepts every event that `decide` and `expiry_events` return. | The store appends a decision's events before applying them; an event `apply` refuses would leave a log that can't be replayed. | Proven: `properties.rs` `apply_accepts_every_decided_event` |
| C2 | Folding the event log, read back from JSON, gives the same state as applying each event when it was decided, derived fields included. | Every daemon start replays the log; replies must not change across a restart. | Proven: `properties.rs` `replaying_the_log_gives_the_same_state` |
| C3 | `decide` is a function of the state, command, request ID and time; a request that granted or completed a lease, decided again under its ID, grants nothing and leaves the leases unchanged. | Hook retries after a lost reply; the store answers a repeated request from its receipt. | Proven: `properties.rs` `a_repeated_request_id_keeps_the_first_answer` |
| C4 | A file in a workspace has live leases of at most one session, and a manual admission is the only live lease on its files. | Write admission: the hook lets a write through only on a lease (ADR 0001). | Proven: `properties.rs` `a_file_has_at_most_one_live_holder` |
| C5 | A lease is never removed; only its status changes, once, from active to completed, expired or invalidated. An active lease is of the current generation. | `apply_lease_granted` refuses a reused lease ID and `apply_lease_ended` refuses to end a lease twice (`crates/langspan-core/src/admission.rs`); status, briefings and the recap read ended leases. | Proven: `properties.rs` `a_lease_only_ends_and_ends_once` |
| C6 | A held write always ends: once a command is decided, no active lease is past its deadline, the expiry events at that time are then empty, and at the latest deadline every lease has ended. A boot invalidates every active lease. | `expiry_events` (`crates/langspan-core/src/lib.rs`) and the store calling it before each command; liveness never extends a lease. | Proven: `properties.rs` `a_held_write_always_ends` |
| C7 | A snapshot read back from JSON gives back the state, and a snapshot taken after any prefix of the log, followed by the rest of the log, gives the same state as the whole log. | Compaction (`SnapshotRecord`, `crates/langspan-core/src/state.rs`): a start from a snapshot must answer as a start from the whole log. | Proven: `properties.rs` `a_snapshot_and_the_rest_of_the_log_give_the_same_state` |
| C8 | The daemon generation only increases: a boot event must name a later generation than the state's. | `Event::Booted` in `apply`; leases, turns and refusals are scoped to one generation. | Proven: `properties.rs` `a_boot_must_advance_the_generation` (every pair of generations 0 to 3) and `a_lease_only_ends_and_ends_once` (never goes back over a run) |
| C9 | A workspace has at most one push turn per target branch, a turn is taken only in the current generation with a later deadline, and every turn ends: released, expired or cleared by a boot. | `apply_turn_taken` (`crates/langspan-core/src/checks.rs`); `langspan land` holds the turn while it pushes. Each line of waiting landings holds at most 8, each ticket once, never the holder's. | Proven: `properties.rs` `one_push_turn_per_target_and_nobody_jumps_the_line`, and `a_held_write_always_ends` (every turn ends by its deadline) |
| C10 | A reserved number of a key is above every earlier number of that key in its scope, so no number is handed out twice. | `apply_reserved` (`crates/langspan-core/src/reservations.rs`, ADR 0044): two sessions must not take the same ADR or migration number. | Proven: `properties.rs` `a_reserved_number_is_never_handed_out_twice` |
| C11 | Each kept list stays within its bound: unacknowledged messages and notes 64 per workspace, check records 64, landings 32, push-turn waiters 8 per target, unsettled refusals 8 per session, known source versions 128 per session. | State size and reply size; status and briefings read the lists whole. | Open |
| C12 | `apply` refuses an event without changing the state. | The contract on `apply` (`crates/langspan-core/src/lib.rs`): it checks references and transitions before it changes anything. The store applies to a copy and swaps it in only after commit, so this is the second line of defense; a client folding reply pages applies in place. | Refuted, then fixed: [#775](https://github.com/Langspan/LangSpan.dev/issues/775). A refused `TurnQueueJoined` left an empty line behind, and a refused `Reserved` a zero counter. Proven since the fix: `properties.rs` `a_refused_event_leaves_the_state_unchanged` (every logged event applied again, to an empty state and to the state after each step) and `a_refused_reservation_leaves_the_counters_unchanged` (every number 0 to 3 after highest 0 to 2) |
| C13 | Nobody jumps the line: a push turn taken while landings wait for it goes to the first of them. | `queue_for_turn` and `decide_take_turn` (`crates/langspan-core/src/checks/turn_queue.rs`, `checks.rs`): a queued landing is promised its place. | Proven: `properties.rs` `one_push_turn_per_target_and_nobody_jumps_the_line` |
| C14 | No host write to a file that another session's interface notice lists, or whose text calls a name the notice changed, within the briefing horizon, is admitted from a session not yet told of that notice. The hold that refuses it tells it, so the retry is admitted. | `interface_hold` (`crates/langspan-core/src/shared.rs`), called by `decide_admit`: a dependent learns of a changed interface before it writes against it (issue #881). Writes made before the change existed are outside it. A newer notice for a file replaces only the same session's older one and carries what that one changed and listed (#895). A write's called names come from the hook (`admit_tool`'s `called`, #917), so a file no scan has listed yet is held too, for a change the break check would alert to (not merged into the writer's checkout, and from a live session if uncommitted); a write whose calls the hook could not find in time, or a client without `interface_calls`, is held for listed files only. A briefing whose in-flight lines show a notice's every change by its new name and signature tells that notice. | Proven: `interface_hold.rs` `no_write_to_a_listed_file_or_calling_a_changed_name_is_admitted_untold` (generated changes to two names, and writes calling some of them), and model-checked for listed files: `interface_hold_model.rs` visits every state of three sessions in two worktrees over three files up to 3 actions deep, counting a change until its session is told a notice that carries it. It first found a newer notice dropping an older one's dependents (#895, fixed). |

## The store, the protocol and the coordinator

The store is `src/store.rs` and `src/store/`; the protocol is
`src/protocol.rs`; the coordinator is `src/daemon.rs`. "Checked by example"
means a test exercises the rule on chosen inputs; it is not counted as
proven.

| ID | Invariant | Relied on | Status |
| --- | --- | --- | --- |
| S1 | A command's events and its request receipt commit in one transaction, and the state in memory changes only after the commit. | `Store::execute`: a reply is never sent for a decision that isn't durable. | Checked by example: `tests/store.rs` `receipt_failure_rolls_back_events_and_does_not_publish_state` |
| S2 | Event sequence numbers strictly increase and are never reused. They are not gap-free: compaction deletes rows, and every legitimate gap is recorded in `chain_gaps`. | Replay reads rows in sequence order; event pages and the hash chain name events by sequence number. | Checked by example: `tests/event_chain.rs` `deleting_a_row_in_the_middle_names_the_next_event`, `the_chain_still_checks_after_compaction` |
| S3 | Each event's digest is the SHA-256 of the previous digest and the event's stored JSON, from a genesis of 64 zeros; the JSON hashed is the JSON stored. | `langspan verify` (`src/store/chain.rs`) detects an edited or deleted event. | Checked by example: `tests/event_chain.rs` `every_event_written_links_the_previous_digest_and_its_json` |
| S4 | A stored snapshot plus the events after it gives the same state as the whole log; compaction compares the two and deletes nothing if they differ. | Every start after a compaction (`src/store/retention.rs`, `src/store/rebuild.rs`). | Proven over 8 seeded random histories: `tests/retention.rs` `snapshot_plus_tail_replay_equals_full_replay_for_random_histories`; the core half is C7 |
| S5 | Compaction never cuts inside an open item: the snapshot point moves back before the event that opened any active lease, push turn, waiting landing or unread message. | An admission open across a compaction stays valid until its deadline. | Checked by example: `tests/retention.rs` `an_admission_open_at_compaction_is_never_cut_and_stays_valid_within_its_ttl` |
| S6 | Compaction is all or nothing: the snapshot, gap records and deletions commit in one transaction. | A coordinator killed during compaction starts from the previous state. | Checked by example: `tests/retention.rs` `a_daemon_killed_mid_compaction_leaves_the_previous_state` |
| S7 | A request answered once is answered from its receipt on a retry with the same command, within the retention window; a different command under the same ID is refused with `request_id_conflict`. | Hook retries after a lost reply; with C3, a retry never grants twice. | Checked by example: `tests/store.rs` `expiry_is_durable_and_retry_keeps_the_original_outcome` and three more |
| S8 | A store opens only at a schema version this build reads, in WAL mode with full synchronous writes; a store from a newer build is refused with the build needed. | Durability of every acknowledged event. | Checked by example: `tests/store.rs` `unsupported_schema_is_rejected_and_wal_is_enabled`; `tests/storage_faults.rs` `sigkill_during_a_burst_of_writes_loses_no_acknowledged_event` |
| S9 | Every open starts a generation exactly one above the last, and a lease is valid only while active, of the current generation and before its deadline, so a restart never revives a grant. | Write admission across restarts; with C6 and C8. | Checked by example: `tests/store.rs` `restart_retains_history_and_intent_but_never_revives_a_grant` |
| S10 | A frame is one newline-terminated line of at most 64 KiB, checked before parsing, and whatever `encode` writes `read_frame` reads back. | Every client and the coordinator (`src/protocol.rs`, `src/daemon/connection.rs`). | Checked by example: `tests/protocol.rs` `frames_are_bounded_and_require_newline` |
| S11 | Every stored event fits one event page (48 KiB less the envelope); otherwise an event-page cursor can never pass it. | `src/store/paging.rs`: event pages and `langspan events`. | Open |
| S12 | The coordinator answers protocol versions 3 to 10, and each version is granted exactly the capabilities introduced at or before it. | Older clients keep working (`src/protocol.rs`). | Checked by example: `tests/protocol.rs` `versions_3_to_10_map_to_their_capability_sets` |
| S13 | One coordinator writes a state directory: it holds a lock on `daemon.lock` for its life, every write reaches it through one channel, and every other reader opens the store read-only. | The single-writer design; replies follow commits. | Checked by example: `tests/daemon.rs` `second_daemon_cannot_replace_live_socket`; `tests/event_replay.rs` `replay_writes_nothing_to_the_store_closed_or_open` |
| S14 | Request IDs the coordinator makes for its own writes are unique, or a second write is answered from the first one's receipt or refused. | Scan outcomes, liveness and seen records in `src/daemon.rs`. | Open: the scan outcome ID is the generation and the millisecond alone |
| S15 | The state directory is owner-only (`0700`), state files are `0600`, neither may be a symbolic link, and the coordinator exits if the directory is opened to others. | The local trust boundary ([threat model](security/threat-model.md)). | Checked by example: `tests/coordinator_lifetime.rs` `a_coordinator_exits_when_its_state_directory_is_opened_to_others` |
| S16 | A state file is replaced by writing a new file and renaming it over the old one, so a crash leaves the old file or the new one, never part of either. | `src/fs/local.rs` `replace_private` (configuration, tokens), the spool, the write journal. The journal renames without an `fsync` first, so after a power loss the new name can hold an empty file. | Open |

## Counts

Found: 30. Proven: 14 (C1 to C10, C13, C14 and S4, and C12 since its fix).
Refuted: 1 (C12, #775, fixed). Checked by example only: 12. Open: 4 (C11,
S11, S14 and S16).
