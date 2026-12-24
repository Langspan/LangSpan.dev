//! Retention for the event log (ADR 0025, J7).
//!
//! A compaction writes the derived state at sequence N into `snapshots` and
//! then deletes the events at or below N, the receipts recorded before the
//! window and the hooks' and scans' receipts a day old: in slices, between
//! requests, whether a person asked for it or the day did. The store starts
//! from the newest snapshot and replays only the events after it. The snapshot is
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
    Command, CompactionReport, ErrorCode, Event, LeaseStatus, MAX_RETENTION_DAYS,
    MIN_RETENTION_DAYS, Outcome, SnapshotRecord, State, apply,
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

const DAY_MS: u64 = 86_400_000;

pub(crate) fn can_keep(days: u32) -> bool {
    (MIN_RETENTION_DAYS..=MAX_RETENTION_DAYS).contains(&days)
}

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

const UPDATE_BASE: i64 = -1;

/// The first start on a store of an earlier build. Its newest snapshot, when no
/// compaction wrote it, followed that build's rules for messages, and the log
/// before it replayed by this build's rules gives another state: it becomes
/// the base no compaction cuts below. No event is replayed for it.
pub(super) fn update(connection: &mut Connection, schema: i64) -> StoreResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (mut state, seq) = snapshot(&transaction)?;
    if seq > compacted_seq(&transaction)? {
        transaction.execute(
            "UPDATE snapshots SET state_json = ?1, cutoff_ms = ?2 WHERE seq = ?3",
            params![restored(&mut state)?, UPDATE_BASE, i64::try_from(seq)?],
        )?;
    }
    transaction.pragma_update(None, "user_version", schema)?;
    transaction.commit()?;
    Ok(())
}

fn update_base(connection: &Connection, keep_days: u32) -> StoreResult<Option<(u64, String)>> {
    let base: Option<(i64, i64)> = connection
        .query_row(
            "SELECT seq, created_at_ms FROM snapshots WHERE cutoff_ms = ?1",
            [UPDATE_BASE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((seq, created)) = base else {
        return Ok(None);
    };
    let from = u64::try_from(created)?.saturating_add(u64::from(keep_days) * DAY_MS);
    Ok(Some((u64::try_from(seq)?, crate::time::clock::utc(from))))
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
    // INVARIANT: an event or snapshot may lack a field added since 0.53.0: an upgrade keeps the events older releases wrote as they are.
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

/// The wall-clock time from which every event is still listed, or
/// `None` when no event was ever removed.
fn since_ms(connection: &Connection) -> StoreResult<Option<u64>> {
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
    open
}

/// The kind and ID of what `event` opens, if it opens something.
fn opening(event: &Event) -> Option<(&'static str, String)> {
    match event {
        Event::LeaseGranted { lease } => Some(("lease", lease.lease_id.clone())),
        Event::TurnTaken { turn } => Some(("turn", turn.turn_id.clone())),
        Event::TurnQueueJoined { waiter } => Some(("waiter", waiter.ticket.clone())),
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

/// Which receipts a compaction deletes: those before the cutoff (`?2`), and
/// a day old (`?1`) those of what hooks and scans repeat, which nothing
/// sends again after an hour. A landing is recorded days later under its ID.
const RECEIPTS_REMOVED: &str = "recorded_at_ms < ?2 OR (recorded_at_ms < ?1
    AND CASE WHEN json_valid(command_json) THEN json_extract(command_json, '$.op') END
        IN ('observe_scan', 'observe_session_liveness', 'workspace_register',
            'session_register', 'session_seen', 'brief',
            'confirm_message_output'))";

/// The first generation marker a compaction keeps: the start of the
/// generation of the oldest event it leaves, or of the newest generation
/// when it leaves none. A definition's history dates an event by the clock
/// anchor of its generation, so that start and every later one stay; older
/// starts go. `i64::MAX` when there is no start to keep.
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

/// What a compaction is worked out from: the log up to `head`, which never
/// changes, and the state it gave there. Holding no connection, it can be
/// worked out beside the coordinator.
pub(crate) struct Basis {
    state: Arc<State>,
    head: i64,
    /// The sequence the log was compacted through before.
    previous: u64,
    keep_days: u32,
    cutoff: u64,
    receipts_before: u64,
}

/// A compaction worked out and checked, with nothing deleted yet.
pub(crate) struct Plan {
    report: CompactionReport,
    previous: u64,
    target: i64,
    cutoff: i64,
    receipts_before: i64,
    anchor: i64,
    snapshot: Option<String>,
    /// The rows of the receipts it deletes.
    receipts: Vec<i64>,
}

impl Plan {
    pub(crate) fn is_empty(&self) -> bool {
        self.snapshot.is_none() && self.report.events == 0 && self.report.receipts == 0
    }

    pub(crate) fn report(&self, applied: bool) -> CompactionReport {
        CompactionReport {
            applied,
            ..self.report.clone()
        }
    }

    /// Write the snapshot, or what the one already there now covers.
    fn write(&self, transaction: &Transaction<'_>, created: u64) -> StoreResult<()> {
        let since = since_ms(transaction)?.unwrap_or(0);
        let since = if self.report.events > 0 {
            since.max(self.report.cutoff_ms)
        } else {
            since
        };
        let since = i64::try_from(since).unwrap_or(i64::MAX);
        let created = i64::try_from(created).unwrap_or(i64::MAX);
        if let Some(json) = &self.snapshot {
            transaction.execute(
                "INSERT OR REPLACE INTO snapshots(seq, state_json, cutoff_ms, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4)",
                params![self.target, json, since, created],
            )?;
            transaction.execute("DELETE FROM snapshots WHERE seq < ?1", [self.target])?;
        } else {
            transaction.execute(
                "UPDATE snapshots SET cutoff_ms = ?1 WHERE seq = ?2",
                params![since, self.target],
            )?;
        }
        Ok(())
    }

    /// Delete the events after `after` and up to `through` that this
    /// compaction removes. Those up to `after` are gone already.
    fn delete_events(
        &self,
        transaction: &Transaction<'_>,
        after: i64,
        through: i64,
    ) -> StoreResult<()> {
        let removed = params![through, self.cutoff, self.anchor];
        super::chain::record_gaps(transaction, after, REMOVED, removed)?;
        transaction.execute(
            &format!("DELETE FROM events WHERE seq > ?4 AND {REMOVED}"),
            params![through, self.cutoff, self.anchor, after],
        )?;
        Ok(())
    }
}

/// A compaction being applied a slice at a time. Its snapshot is written, so
/// the log already counts as compacted; one stopped part way leaves rows that
/// the next compaction deletes.
pub(super) struct Deleting {
    plan: Plan,
    /// The sequence through which this compaction's events are gone.
    after: i64,
    events_done: bool,
}

/// How many events one slice deletes at most.
const SLICE_EVENTS: i64 = 256;
/// How long one slice deletes receipts before it commits.
const SLICE_TIME: Duration = Duration::from_millis(2);
const INCREMENTAL: i64 = 2;
const ONE_FREE_PAGE_IN: i64 = 5;
const STEP_PAGES: i64 = 16;

impl Deleting {
    /// Delete the next slice in `transaction`; whether nothing is left.
    fn slice(&mut self, transaction: &Transaction<'_>) -> StoreResult<bool> {
        if !self.events_done {
            let last: Option<i64> = transaction.query_row(
                &format!(
                    "SELECT max(seq) FROM (SELECT seq FROM events
                     WHERE seq > ?4 AND {REMOVED} ORDER BY seq LIMIT ?5)"
                ),
                params![
                    self.plan.target,
                    self.plan.cutoff,
                    self.plan.anchor,
                    self.after,
                    SLICE_EVENTS
                ],
                |row| row.get(0),
            )?;
            let Some(last) = last else {
                self.events_done = true;
                return Ok(self.plan.receipts.is_empty());
            };
            self.plan.delete_events(transaction, self.after, last)?;
            super::chain::merge_gaps(transaction, self.after, last)?;
            self.after = last;
            return Ok(false);
        }
        let started = Instant::now();
        let mut delete = transaction
            .prepare_cached("DELETE FROM receipts WHERE rowid = ?1 AND recorded_at_ms < ?2")?;
        while let Some(row) = self.plan.receipts.pop() {
            delete.execute([row, self.plan.receipts_before])?;
            if started.elapsed() >= SLICE_TIME {
                break;
            }
        }
        Ok(self.plan.receipts.is_empty())
    }
}

/// How many receipts at `path` this build cannot read. Each page is a read of
/// its own, so none holds back the coordinator's checkpoints.
pub(crate) fn unreadable_receipts(path: &Path) -> StoreResult<u64> {
    let connection = read_only(path)?;
    let mut statement = connection.prepare(
        "SELECT rowid, command_json, outcome_json FROM receipts
         WHERE rowid > ?1 ORDER BY rowid LIMIT 4096",
    )?;
    let (mut unreadable, mut after) = (0, i64::MIN);
    loop {
        let before = after;
        let mut rows = statement.query([after])?;
        while let Some(row) = rows.next()? {
            after = row.get(0)?;
            let (command, outcome) = (row.get_ref(1)?.as_str()?, row.get_ref(2)?.as_str()?);
            if serde_json::from_str::<Command>(command).is_err()
                || serde_json::from_str::<Outcome>(outcome).is_err()
            {
                unreadable += 1;
            }
        }
        if after == before {
            return Ok(unreadable);
        }
    }
}

fn read_only(path: &Path) -> StoreResult<Connection> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    #[cfg(test)]
    let connection = super::work::counted(connection, path);
    connection.busy_timeout(Duration::from_millis(250))?;
    Ok(connection)
}

impl Basis {
    /// Work out the compaction on a connection of its own to the store at
    /// `path`, while the coordinator goes on answering.
    pub(crate) fn plan_beside(&self, path: &Path) -> StoreResult<Result<Plan, Outcome>> {
        self.plan(&read_only(path)?)
    }

    /// What the compaction would delete, with its snapshot checked, or why it
    /// is refused. Takes as long as replaying the events after the previous
    /// snapshot.
    fn plan(&self, connection: &Connection) -> StoreResult<Result<Plan, Outcome>> {
        let previous = self.previous;
        let cutoff_sql = i64::try_from(self.cutoff).unwrap_or(i64::MAX);
        let candidate: Option<i64> = connection.query_row(
            "SELECT max(seq) FROM events WHERE seq > ?1 AND recorded_at_ms < ?2 AND seq <= ?3",
            params![i64::try_from(previous)?, cutoff_sql, self.head],
            |row| row.get(0),
        )?;
        let mut target = candidate.map_or(Ok(previous), u64::try_from)?.max(previous);
        let mut held_by = None;
        let open = open_items(&self.state);
        if target > previous && !open.is_empty() {
            let mut statement = connection.prepare(
                "SELECT seq, event_json FROM events
                 WHERE seq > ?1 AND seq <= ?2
                   AND json_extract(event_json, '$.type')
                       IN ('lease_granted', 'turn_taken', 'turn_queue_joined')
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
        if let Some((base, from)) = update_base(connection, self.keep_days)?
            && previous < target
            && target < base
        {
            target = previous;
            held_by.get_or_insert_with(|| {
                format!("the update of this store at event {base}: a compaction can remove what is older from {from} on, once the {} days kept have passed it", self.keep_days)
            });
        }
        let target = target.max(previous);
        let snapshot = if target > previous {
            match self.verified_snapshot(connection, target) {
                Ok(Ok(json)) => Some(json),
                _ if compacted_seq(connection)? != previous => {
                    return Err("the log was compacted while this compaction was worked out".into());
                }
                Err(error) => return Err(error),
                Ok(Err(fields)) => {
                    crate::text::log_line::log_json(&serde_json::json!({
                        "level": "error",
                        "event": "compaction_aborted",
                        "snapshot_seq": target,
                        "differs": fields,
                        "detail": "the snapshot and the events after it do not give the state full replay gives; nothing was deleted",
                    }));
                    return Ok(Err(Outcome::Error {
                        code: ErrorCode::SnapshotMismatch.into(),
                        message: format!(
                            "the snapshot at event {target} and the events after it do not give the state the daemon holds (it differs in {}); nothing was deleted",
                            fields.join(", ")
                        ),
                    }));
                }
            }
        } else {
            None
        };
        let target_sql = i64::try_from(target)?;
        let anchor_sql = anchor_from(connection, target_sql, cutoff_sql)?;
        let (events, event_bytes, first_seq, last_seq): (i64, i64, Option<i64>, Option<i64>) =
            connection.query_row(
                &format!(
                    "SELECT count(*), coalesce(sum(length(event_json)), 0), min(seq), max(seq)
                     FROM events WHERE {REMOVED}"
                ),
                params![target_sql, cutoff_sql, anchor_sql],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let mut statement = connection.prepare(&format!(
            "SELECT rowid, length(request_id) + length(command_json) + length(outcome_json)
             FROM receipts WHERE {RECEIPTS_REMOVED}"
        ))?;
        let receipts_before = i64::try_from(self.receipts_before).unwrap_or(i64::MAX);
        let mut rows = statement.query([receipts_before, cutoff_sql])?;
        let (mut receipts, mut receipt_bytes) = (Vec::new(), 0u64);
        while let Some(row) = rows.next()? {
            receipts.push(row.get(0)?);
            receipt_bytes += u64::try_from(row.get::<_, i64>(1)?)?;
        }
        let report = CompactionReport {
            applied: true,
            keep_days: self.keep_days,
            cutoff_ms: self.cutoff,
            snapshot_seq: (target > 0).then_some(target),
            events: u64::try_from(events)?,
            first_seq: first_seq.map(u64::try_from).transpose()?,
            last_seq: last_seq.map(u64::try_from).transpose()?,
            receipts: u64::try_from(receipts.len())?,
            bytes: u64::try_from(event_bytes)?.saturating_add(receipt_bytes),
            held_by,
        };
        Ok(Ok(Plan {
            report,
            previous,
            target: target_sql,
            cutoff: cutoff_sql,
            receipts_before,
            anchor: anchor_sql,
            snapshot,
            receipts,
        }))
    }

    /// The state at `target` as snapshot JSON, if that snapshot read back
    /// with the events after it applied gives the state the daemon holds;
    /// otherwise the fields that differ.
    fn verified_snapshot(
        &self,
        connection: &Connection,
        target: u64,
    ) -> StoreResult<Result<String, Vec<String>>> {
        let (mut state, from) = snapshot_at(connection, target)?
            .ok_or("a compaction removed events after the snapshot it would write")?;
        let mut taken = None;
        replay_after(
            connection,
            &mut state,
            from,
            Some(u64::try_from(self.head)?),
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

impl Store {
    /// Compact the log to the last `keep_days` days, slice after slice; with
    /// `apply` false, report what would go and delete nothing.
    pub fn compact(&mut self, keep_days: u32, apply: bool) -> StoreResult<Outcome> {
        if !can_keep(keep_days) {
            return Ok(Outcome::Error {
                code: ErrorCode::InvalidRetention.into(),
                message: format!(
                    "keep_days must be between {MIN_RETENTION_DAYS} and {MAX_RETENTION_DAYS}: a retry whose receipt was removed is answered as a new request"
                ),
            });
        }
        if apply {
            self.chain_all()?;
        }
        let plan = match self.compaction_basis(keep_days)?.plan(&self.connection)? {
            Ok(plan) => plan,
            Err(refused) => return Ok(refused),
        };
        let report = plan.report(apply);
        if apply && !plan.is_empty() {
            self.begin_compaction(plan)?;
            while self.compaction_step()?.is_none() {}
        }
        Ok(Outcome::Compaction { report })
    }

    /// The log and state as they are now, to work out a compaction from.
    pub(crate) fn compaction_basis(&self, keep_days: u32) -> StoreResult<Basis> {
        let now = (self.wall_ms)();
        Ok(Basis {
            state: self.state_snapshot(),
            head: self.connection.query_row(
                "SELECT coalesce(max(seq), 0) FROM events",
                [],
                |row| row.get(0),
            )?,
            previous: self.compacted_seq,
            keep_days,
            cutoff: now.saturating_sub(u64::from(keep_days) * DAY_MS),
            receipts_before: now.saturating_sub(DAY_MS),
        })
    }

    /// Start applying `plan` a slice at a time, by [`Self::compaction_step`].
    /// Refused when the log was compacted, or left with rows to chain, since
    /// the plan was worked out.
    pub(crate) fn begin_compaction(&mut self, plan: Plan) -> StoreResult<()> {
        if self.compacted_seq != plan.previous || self.chain_pending() || self.deleting.is_some() {
            return Err("the log changed while its compaction was worked out".into());
        }
        let created = (self.wall_ms)();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        plan.write(&transaction, created)?;
        #[cfg(unix)]
        if let Some(gate) = self.compaction_gate.take() {
            super::fixture_gate::wait(&gate, Duration::from_secs(10))?;
        }
        transaction.commit()?;
        self.compacted_seq = compacted_seq(&self.connection)?;
        self.deleting = Some(Deleting {
            plan,
            after: 0,
            events_done: false,
        });
        Ok(())
    }

    pub(crate) fn compacting(&self) -> Option<&CompactionReport> {
        self.deleting.as_ref().map(|deleting| &deleting.plan.report)
    }

    /// Delete the next slice of the compaction being applied, if one is, and
    /// say what it deleted once nothing is left. A slice that fails ends it.
    pub(crate) fn compaction_step(&mut self) -> StoreResult<Option<CompactionReport>> {
        let Some(mut deleting) = self.deleting.take() else {
            return Ok(None);
        };
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done = deleting.slice(&transaction)?;
        transaction.commit()?;
        if done {
            return Ok(Some(deleting.plan.report));
        }
        self.deleting = Some(deleting);
        Ok(None)
    }

    /// Whether more can be given back; never in a file of 0.70.0 or earlier.
    pub(crate) fn give_space_back(&self) -> StoreResult<bool> {
        let number = |pragma| {
            self.connection
                .pragma_query_value(None, pragma, |row| row.get::<_, i64>(0))
        };
        if number("auto_vacuum")? != INCREMENTAL
            || number("freelist_count")? * ONE_FREE_PAGE_IN <= number("page_count")?
        {
            return Ok(false);
        }
        let mut step = self
            .connection
            .prepare(&format!("PRAGMA incremental_vacuum({STEP_PAGES})"))?;
        let mut pages = step.query([])?;
        while pages.next()?.is_some() {}
        Ok(true)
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
            "DELETE FROM snapshots WHERE seq < ?1 AND cutoff_ms = 0",
            [head],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod tests;
