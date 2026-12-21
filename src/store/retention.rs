//! Retention for the event log (ADR 0025, J7).
//!
//! A compaction writes the derived state at sequence N into `snapshots` and
//! deletes, in the same transaction, the events at or below N and the
//! receipts recorded before the window. The store then starts from the
//! newest snapshot and replays only the events after it. The snapshot is
//! checked first: the snapshot read back from its JSON, with the events
//! after N applied, must equal the state the daemon holds, or nothing is
//! deleted.
//!
//! The coordinator also writes a snapshot that deletes nothing every
//! `SNAPSHOT_EVERY` events, so a start replays only the events after it.
//! Its `cutoff_ms` is zero, so it never reads as a compaction: the store is
//! compacted through the newest snapshot with a nonzero `cutoff_ms`, which
//! only a compaction that deleted events writes, and every event after that
//! one is still in the log.

use super::{Store, StoreResult, redact_event};
use langspan_core::{
    CompactionReport, ErrorCode, Event, LeaseStatus, MAX_RETENTION_DAYS, MIN_RETENTION_DAYS,
    Outcome, SnapshotRecord, State, apply,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::BTreeMap;

const DAY_MS: u64 = 86_400_000;

/// How many events the coordinator commits between two snapshots that
/// delete nothing: a start replays at most this many plus its own. Measured
/// in issue #1921 on a 564,000-event store: a write of its 2.4 MB state
/// took 13 ms, and replay 9 µs an event (13.5 µs in the field), so a start
/// replays for under 0.7 s.
pub(super) const SNAPSHOT_EVERY: u64 = 50_000;

/// The newest snapshot and its sequence, or the empty state at zero.
pub(super) fn snapshot(connection: &Connection) -> StoreResult<(State, u64)> {
    Ok(snapshot_row(connection, i64::MAX)?.unwrap_or_default())
}

/// The newest snapshot at or below `at`, if there is one.
fn snapshot_row(connection: &Connection, at: i64) -> StoreResult<Option<(State, u64)>> {
    let newest: Option<(i64, String)> = connection
        .query_row(
            "SELECT seq, state_json FROM snapshots WHERE seq <= ?1 ORDER BY seq DESC LIMIT 1",
            [at],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((sequence, json)) = newest else {
        return Ok(None);
    };
    let record: SnapshotRecord = serde_json::from_str(&json).map_err(|error| {
        format!("the state snapshot at event {sequence} cannot be read by this build: {error}")
    })?;
    Ok(Some((record.into_state(), u64::try_from(sequence)?)))
}

/// The sequence through which a compaction removed events: the newest
/// snapshot a compaction that deleted events wrote, or zero when none did.
pub(super) fn compacted_seq(connection: &Connection) -> StoreResult<u64> {
    let seq: i64 = connection.query_row(
        "SELECT coalesce(max(seq), 0) FROM snapshots WHERE cutoff_ms > 0",
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(seq)?)
}

/// The newest snapshot at or below `at`, or the empty state at zero when
/// there is none; `None` when a compaction removed events after `at`, so
/// the state at `at` cannot be rebuilt.
pub(super) fn snapshot_at(connection: &Connection, at: u64) -> StoreResult<Option<(State, u64)>> {
    if compacted_seq(connection)? > at {
        return Ok(None);
    }
    Ok(Some(
        snapshot_row(connection, i64::try_from(at).unwrap_or(i64::MAX))?.unwrap_or_default(),
    ))
}

/// Apply the events after `from`, up to `to` when given, to `state` in
/// order, calling `before` with each event's sequence and the state just
/// before that event is applied.
pub(super) fn replay_after(
    connection: &Connection,
    state: &mut State,
    from: u64,
    to: Option<u64>,
    mut before: impl FnMut(u64, &mut State) -> StoreResult<()>,
) -> StoreResult<()> {
    // INVARIANT: Pre-0.53.0 tolerances in replay and snapshot readers must stay until older stores are past retention or refused; oldest_writer is best-effort (pre-0.55 rollbacks do not lower it).
    let mut statement = connection
        .prepare("SELECT seq, event_json FROM events WHERE seq > ?1 AND seq <= ?2 ORDER BY seq")?;
    let to = to.map_or(Ok(i64::MAX), i64::try_from)?;
    let mut rows = statement.query([i64::try_from(from)?, to])?;
    while let Some(row) = rows.next()? {
        let sequence: i64 = row.get(0)?;
        if sequence <= 0 {
            return Err("event history contains a non-positive sequence".into());
        }
        let json: String = row.get(1)?;
        let mut event: Event = serde_json::from_str(&json)
            .map_err(|error| format!("invalid persisted event at sequence {sequence}: {error}"))?;
        redact_event(&mut event);
        before(u64::try_from(sequence)?, state)?;
        apply(state, &event).map_err(|error| {
            format!("invalid persisted transition at sequence {sequence}: {error}")
        })?;
    }
    Ok(())
}

/// The wall-clock time from which every publication is still listed, or
/// `None` when no event was ever removed.
pub(super) fn since_ms(connection: &Connection) -> StoreResult<Option<u64>> {
    let since: Option<i64> =
        connection.query_row("SELECT max(cutoff_ms) FROM snapshots", [], |row| row.get(0))?;
    Ok(since
        .and_then(|ms| u64::try_from(ms).ok())
        .filter(|ms| *ms > 0))
}

/// What is open now, keyed by the kind and ID its opening event carries,
/// with how a person would name it. A snapshot never cuts inside one.
fn open_items(state: &State) -> BTreeMap<(&'static str, String), String> {
    let mut open = BTreeMap::new();
    for lease in state.leases().values() {
        if lease.status == LeaseStatus::Active {
            open.insert(
                ("lease", lease.lease_id.clone()),
                format!(
                    "the open admission {} of session {}",
                    lease.lease_id, lease.session_id
                ),
            );
        }
    }
    for turn in state.turns().values() {
        open.insert(
            ("turn", turn.turn_id.clone()),
            format!("the push turn {} onto {}", turn.turn_id, turn.onto),
        );
    }
    for waiter in state.turn_queues().values().flatten() {
        open.insert(
            ("waiter", waiter.ticket.clone()),
            format!("the landing {} waiting for {}", waiter.ticket, waiter.onto),
        );
    }
    for message in state.messages().values().flatten() {
        open.insert(
            ("message", message.message_id.clone()),
            format!("the pending message {}", message.message_id),
        );
    }
    open
}

/// The kind and ID of what `event` opens, if it opens something.
fn opening(event: &Event) -> Option<(&'static str, String)> {
    match event {
        Event::LeaseGranted { lease } => Some(("lease", lease.lease_id.clone())),
        Event::TurnTaken { turn } => Some(("turn", turn.turn_id.clone())),
        Event::TurnQueueJoined { waiter } => Some(("waiter", waiter.ticket.clone())),
        Event::MessageSent { message, .. } => Some(("message", message.message_id.clone())),
        _ => None,
    }
}

/// `state` written as a snapshot and read back, so that what is checked is
/// what a later start would load.
fn restored(state: &mut State) -> StoreResult<String> {
    let json = serde_json::to_string(&SnapshotRecord::of(state))?;
    *state = serde_json::from_str::<SnapshotRecord>(&json)?.into_state();
    Ok(json)
}

/// The top-level state fields in which `left` and `right` differ, as a
/// snapshot records them; a field no snapshot records is named as such.
fn differences(left: &State, right: &State) -> Vec<String> {
    let fields = |state: &State| {
        let Ok(serde_json::Value::Object(mut record)) =
            serde_json::to_value(SnapshotRecord::of(state))
        else {
            return None;
        };
        let Some(serde_json::Value::Object(mut fields)) = record.remove("state") else {
            return None;
        };
        fields.extend(record);
        Some(fields)
    };
    let (Some(left), Some(right)) = (fields(left), fields(right)) else {
        return vec!["state".into()];
    };
    let named: Vec<String> = left
        .keys()
        .chain(right.keys().filter(|key| !left.contains_key(*key)))
        .filter(|key| left.get(*key) != right.get(*key))
        .cloned()
        .collect();
    if named.is_empty() {
        vec!["a field no snapshot records".into()]
    } else {
        named
    }
}

/// Which events a compaction deletes: those at or below the snapshot
/// sequence `?1` recorded before the cutoff `?2`, except the generation
/// markers from `?3` on, which date the events left (see `anchor_from`).
const REMOVED: &str = concat!(
    "seq <= ?1 AND recorded_at_ms < ?2 AND NOT (seq >= ?3 AND ",
    generation_marker!(),
    ")"
);

/// The first generation marker a compaction keeps: the start of the
/// generation of the oldest event it leaves, or of the newest generation
/// when it leaves none. `today` places an event on a day by the clock anchor
/// of its generation, so that start and every later one stay; older starts
/// go. `i64::MAX` when there is no start to keep.
fn anchor_from(connection: &Connection, target: i64, cutoff: i64) -> StoreResult<i64> {
    let first_left: Option<i64> = connection.query_row(
        "SELECT min(seq) FROM events WHERE seq > ?1 OR recorded_at_ms >= ?2",
        params![target, cutoff],
        |row| row.get(0),
    )?;
    let start: Option<i64> = connection.query_row(
        "SELECT max(seq) FROM events WHERE seq < ?1
           AND json_valid(event_json) AND json_extract(event_json, '$.type') = 'booted'",
        [first_left.unwrap_or(i64::MAX)],
        |row| row.get(0),
    )?;
    Ok(start.unwrap_or(i64::MAX))
}

pub(super) struct ChainedLog(());

impl ChainedLog {
    pub(super) fn new() -> Self {
        Self(())
    }
}

impl Store {
    /// Compact the log to the last `keep_days` days; with `apply` false,
    /// report what would go and delete nothing. Takes as long as replaying
    /// the events after the previous snapshot, once to find the new one
    /// and check it.
    pub fn compact(&mut self, keep_days: u32, apply: bool) -> StoreResult<Outcome> {
        if !(MIN_RETENTION_DAYS..=MAX_RETENTION_DAYS).contains(&keep_days) {
            return Ok(Outcome::Error {
                code: ErrorCode::InvalidRetention.into(),
                message: format!(
                    "keep_days must be between {MIN_RETENTION_DAYS} and {MAX_RETENTION_DAYS}: a retry whose receipt was removed is answered as a new request"
                ),
            });
        }
        let chained = apply.then(|| self.chain_all()).transpose()?;
        let cutoff = (self.wall_ms)().saturating_sub(u64::from(keep_days) * DAY_MS);
        let cutoff_sql = i64::try_from(cutoff).unwrap_or(i64::MAX);
        let previous = self.compacted_seq;
        let candidate: Option<i64> = self.connection.query_row(
            "SELECT max(seq) FROM events WHERE seq > ?1 AND recorded_at_ms < ?2",
            params![i64::try_from(previous)?, cutoff_sql],
            |row| row.get(0),
        )?;
        let mut target = candidate.map_or(Ok(previous), u64::try_from)?.max(previous);
        let mut held_by = None;
        let open = open_items(&self.state);
        if target > previous && !open.is_empty() {
            let mut statement = self.connection.prepare(
                "SELECT seq, event_json FROM events
                 WHERE seq > ?1 AND seq <= ?2
                   AND json_extract(event_json, '$.type')
                       IN ('lease_granted', 'turn_taken', 'turn_queue_joined', 'message_sent')
                 ORDER BY seq",
            )?;
            let mut rows =
                statement.query(params![i64::try_from(previous)?, i64::try_from(target)?])?;
            while let Some(row) = rows.next()? {
                let sequence = u64::try_from(row.get::<_, i64>(0)?)?;
                let event: Event = serde_json::from_str(&row.get::<_, String>(1)?)?;
                if let Some(name) = opening(&event).and_then(|key| open.get(&key)) {
                    target = sequence - 1;
                    held_by = Some(format!("{name}, opened at event {sequence}"));
                    break;
                }
            }
        }
        let target = target.max(previous);
        let snapshot = if target > previous {
            match self.verified_snapshot(target)? {
                Ok(json) => Some(json),
                Err(fields) => {
                    crate::text::log_line::log_json(&serde_json::json!({
                        "level": "error",
                        "event": "compaction_aborted",
                        "snapshot_seq": target,
                        "differs": fields,
                        "detail": "the snapshot and the events after it do not give the state full replay gives; nothing was deleted",
                    }));
                    return Ok(Outcome::Error {
                        code: ErrorCode::SnapshotMismatch.into(),
                        message: format!(
                            "the snapshot at event {target} and the events after it do not give the state the daemon holds (it differs in {}); nothing was deleted",
                            fields.join(", ")
                        ),
                    });
                }
            }
        } else {
            None
        };
        let target_sql = i64::try_from(target)?;
        let anchor_sql = anchor_from(&self.connection, target_sql, cutoff_sql)?;
        let (events, event_bytes, first_seq, last_seq): (i64, i64, Option<i64>, Option<i64>) =
            self.connection.query_row(
                &format!(
                    "SELECT count(*), coalesce(sum(length(event_json)), 0), min(seq), max(seq)
                     FROM events WHERE {REMOVED}"
                ),
                params![target_sql, cutoff_sql, anchor_sql],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let (receipts, receipt_bytes): (i64, i64) = self.connection.query_row(
            "SELECT count(*),
                    coalesce(sum(length(request_id) + length(command_json) + length(outcome_json)), 0)
             FROM receipts WHERE recorded_at_ms < ?1",
            [cutoff_sql],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let report = CompactionReport {
            applied: apply,
            keep_days,
            cutoff_ms: cutoff,
            snapshot_seq: (target > 0).then_some(target),
            events: u64::try_from(events)?,
            first_seq: first_seq.map(u64::try_from).transpose()?,
            last_seq: last_seq.map(u64::try_from).transpose()?,
            receipts: u64::try_from(receipts)?,
            bytes: u64::try_from(event_bytes)?.saturating_add(u64::try_from(receipt_bytes)?),
            held_by,
        };
        let Some(chained) = chained else {
            return Ok(Outcome::Compaction { report });
        };
        if snapshot.is_none() && events == 0 && receipts == 0 {
            return Ok(Outcome::Compaction { report });
        }
        self.apply_compaction(
            chained,
            target_sql,
            cutoff,
            cutoff_sql,
            anchor_sql,
            events,
            snapshot.as_deref(),
        )?;
        Ok(Outcome::Compaction { report })
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_compaction(
        &mut self,
        _chained: ChainedLog,
        target_sql: i64,
        cutoff: u64,
        cutoff_sql: i64,
        anchor_sql: i64,
        events: i64,
        snapshot: Option<&str>,
    ) -> StoreResult<()> {
        let since = since_ms(&self.connection)?.unwrap_or(0);
        let since = if events > 0 { since.max(cutoff) } else { since };
        let since_sql = i64::try_from(since).unwrap_or(i64::MAX);
        let created = i64::try_from((self.wall_ms)()).unwrap_or(i64::MAX);
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(json) = snapshot {
            transaction.execute(
                "INSERT OR REPLACE INTO snapshots(seq, state_json, cutoff_ms, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4)",
                params![target_sql, json, since_sql, created],
            )?;
            transaction.execute("DELETE FROM snapshots WHERE seq < ?1", [target_sql])?;
        } else {
            transaction.execute(
                "UPDATE snapshots SET cutoff_ms = ?1 WHERE seq = ?2",
                params![since_sql, target_sql],
            )?;
        }
        super::chain::record_gaps(
            &transaction,
            REMOVED,
            params![target_sql, cutoff_sql, anchor_sql],
        )?;
        transaction.execute(
            &format!("DELETE FROM events WHERE {REMOVED}"),
            params![target_sql, cutoff_sql, anchor_sql],
        )?;
        transaction.execute(
            "DELETE FROM receipts WHERE recorded_at_ms < ?1",
            [cutoff_sql],
        )?;
        #[cfg(unix)]
        if let Some(gate) = self.compaction_gate.take() {
            super::fixture_gate::wait(&gate, std::time::Duration::from_secs(10))?;
        }
        transaction.commit()?;
        self.compacted_seq = compacted_seq(&self.connection)?;
        Ok(())
    }

    /// Write the state at the newest event as a snapshot that deletes
    /// nothing, so that a start replays only the events after it. It is
    /// checked as a compaction's is: read back from its JSON, it must equal
    /// the state the daemon holds, or it is not written and the fields that
    /// differ are logged. Snapshots older than it that no compaction wrote
    /// are replaced; the one a compaction wrote stays.
    pub(super) fn write_snapshot(&mut self) -> StoreResult<()> {
        let (head, newest): (i64, i64) = self.connection.query_row(
            "SELECT coalesce((SELECT max(seq) FROM events), 0),
                    coalesce((SELECT max(seq) FROM snapshots), 0)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if head <= newest {
            return Ok(());
        }
        let json = serde_json::to_string(&SnapshotRecord::of(&self.state))?;
        let read_back = serde_json::from_str::<SnapshotRecord>(&json)?.into_state();
        if read_back != *self.state {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "warn",
                "event": "snapshot_skipped",
                "snapshot_seq": head,
                "differs": differences(&read_back, &self.state),
                "detail": "the snapshot read back does not give the state the daemon holds; it was not written, and the next start replays the events instead",
            }));
            return Ok(());
        }
        let created = i64::try_from((self.wall_ms)()).unwrap_or(i64::MAX);
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO snapshots(seq, state_json, cutoff_ms, created_at_ms)
             VALUES (?1, ?2, 0, ?3)",
            params![head, json, created],
        )?;
        transaction.execute(
            "DELETE FROM snapshots WHERE seq < ?1 AND cutoff_ms <= 0",
            [head],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// The state at `target` as snapshot JSON, if that snapshot read back
    /// with the events after it applied gives the state the daemon holds;
    /// otherwise the fields that differ.
    fn verified_snapshot(&self, target: u64) -> StoreResult<Result<String, Vec<String>>> {
        let (mut state, from) = snapshot_at(&self.connection, target)?
            .ok_or("a compaction removed events after the snapshot it would write")?;
        let mut taken = None;
        replay_after(
            &self.connection,
            &mut state,
            from,
            None,
            |sequence, state| {
                if taken.is_none() && sequence > target {
                    taken = Some(restored(state)?);
                }
                Ok(())
            },
        )?;
        let json = match taken {
            Some(json) => json,
            None => restored(&mut state)?,
        };
        if state == *self.state {
            Ok(Ok(json))
        } else {
            Ok(Err(differences(&state, &self.state)))
        }
    }
}
