//! Reads answered from the event log: the dashboard's refusals, the daily
//! account, a recap's catch-up, the report, the refusal count, a
//! definition's history and a workspace's changes.

use super::fit::fits;
use super::sql::{
    ANCHOR_LOOKUP, ANCHORS, FORGETTING_LOOKUP, GRANTS_AFTER, HISTORY_BEFORE, HISTORY_FOLLOWING,
    INTENT_EVENTS_BEFORE, MOVES_LOOKUP, REFUSAL_EARLIER, REFUSAL_ROWS, RETRACTION_LOOKUP,
};
use super::{
    HISTORY_BUDGET_BYTES, PAGE_BUDGET_BYTES, RETRY_LOOKAHEAD, Store, StoreResult, retention,
    wall_now_ms,
};
use langspan_core::{
    ClockAnchor, Command, DASHBOARD_ITEMS, DENIAL_WINDOW, DenialRecord, Denials, Event,
    HISTORY_EVENTS, HISTORY_MOVES, HistoryQuery, LeaseStatus, Outcome, RecordedEvent, ReportQuery,
    TodayQuery, TodayWindow, dashboard_denials, definition_history,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

/// Before the events a report reads: sessions holding an intent, each with
/// its intent's workspace, each session's workspace, and what of these is
/// known when only part of the older history was folded (`None`: all).
type ReportHistory = (
    BTreeMap<String, String>,
    BTreeMap<String, String>,
    Option<langspan_core::ReportKnown>,
);

/// The report's refusal window (H9): `REFUSAL_WINDOW_MS`, or for tests only
/// `LANGSPAN_TEST_REFUSAL_WINDOW_MS`, between 100 ms and that, so a test can
/// see a refusal abandoned without waiting 30 minutes. Not a setting: it is
/// undocumented for users and can only shorten the window.
fn refusal_window_ms() -> u64 {
    std::env::var("LANGSPAN_TEST_REFUSAL_WINDOW_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map(|ms| ms.clamp(100, langspan_core::REFUSAL_WINDOW_MS))
        .unwrap_or(langspan_core::REFUSAL_WINDOW_MS)
}

/// What no account of the log reads, and most of an idle log is.
const UNREAD: [&str; 2] = [
    r#"{"type":"scan_coverage_observed","#,
    r#"{"type":"session_liveness_observed","#,
];

/// Events kept between daily accounts; a compaction drops them.
#[derive(Default)]
pub(super) struct Newest {
    limit: usize,
    events: Vec<RecordedEvent>,
}

impl Newest {
    pub(super) fn read(
        &mut self,
        connection: &Connection,
        limit: usize,
    ) -> StoreResult<&[RecordedEvent]> {
        if self.limit != limit {
            *self = Self {
                limit,
                events: Vec::new(),
            };
        }
        let after = self.events.last().map_or(0, |last| last.seq);
        let new = Store::events_after(connection, after, limit)?;
        if new.len() == limit {
            self.events = new;
        } else {
            self.events.extend(new);
        }
        if self.events.len() > limit + limit / 4 {
            self.events.drain(..self.events.len() - limit);
        }
        let older = self.events.len().saturating_sub(limit);
        Ok(self.events.get(older..).unwrap_or_default())
    }
}

impl Store {
    /// Recent refusals for the dashboard. Conflicts are receipts, not
    /// events, and carry no time; stale-source refusals are the events that
    /// recorded what a refused session was told. Only the newest
    /// `DENIAL_WINDOW` rows of each table are searched, so the cost of a read
    /// does not grow with history.
    pub(super) fn denials(&self, now_ms: u64) -> StoreResult<Denials> {
        let page = i64::try_from(DASHBOARD_ITEMS / 2 + 1)?;
        let window = i64::from(DENIAL_WINDOW);
        let conflicts = self.refused_receipts("conflict", window, page)?;
        let semantic = self.refused_receipts("semantic_conflict", window, -1)?;
        let mut statement = self.connection.prepare(
            r#"SELECT event_json FROM events
             WHERE seq > (SELECT coalesce(max(seq), 0) FROM events) - ?1
               AND event_json LIKE '{"type":"source_observed",%'
               AND json_extract(event_json, '$.origin') = 'refused'
             ORDER BY seq DESC LIMIT ?2"#,
        )?;
        let mut rows = statement.query(params![window, page])?;
        let mut refusals = Vec::new();
        while let Some(row) = rows.next()? {
            if let Event::SourceObserved {
                session_id,
                files,
                at_ms,
                generation,
                ..
            } = serde_json::from_str(&row.get::<_, String>(0)?)?
            {
                refusals.push(DenialRecord {
                    session_id,
                    paths: files.into_iter().map(|file| file.path).collect(),
                    holders: Vec::new(),
                    at_ms: Some(at_ms),
                    generation: Some(generation),
                    semantic: None,
                    receipt: None,
                });
            }
        }
        Ok(dashboard_denials(
            &self.state,
            &self.semantic_claims,
            now_ms,
            conflicts,
            refusals,
            semantic,
            &self.lease_grants()?,
        )
        .0)
    }

    pub(super) fn deferred_landings(&self) -> BTreeSet<String> {
        self.connection
            .path()
            .and_then(|db| std::path::Path::new(db).parent())
            .map(|directory| super::land_queue::deferred_sessions(directory, &self.state))
            .unwrap_or_default()
    }

    pub(super) fn paused(&self, now_ms: u64) -> StoreResult<BTreeSet<String>> {
        let semantic = self.refused_receipts("semantic_conflict", i64::from(DENIAL_WINDOW), -1)?;
        let mut conflicts = self.refused_receipts("conflict", i64::from(DENIAL_WINDOW), -1)?;
        for collision in self.all_collisions(true)?.items {
            if collision.kind == langspan_core::CollisionKind::Conflict
                && collision.state == langspan_core::CollisionState::Open
                && let Some((requester, holders)) = collision.sessions.split_first()
            {
                conflicts.push(DenialRecord {
                    session_id: requester.clone(),
                    holders: holders.to_vec(),
                    paths: collision.paths,
                    at_ms: None,
                    generation: None,
                    semantic: None,
                    receipt: None,
                });
            }
        }
        let (_, mut paused) = dashboard_denials(
            &self.state,
            &self.semantic_claims,
            now_ms,
            conflicts,
            Vec::new(),
            semantic,
            &self.lease_grants()?,
        );
        paused.extend(self.deferred_landings());
        Ok(paused)
    }

    fn lease_grants(&self) -> StoreResult<BTreeMap<String, u64>> {
        let mut statement = self
            .connection
            .prepare("SELECT rowid FROM receipts WHERE request_id = ?1")?;
        let mut grants = BTreeMap::new();
        for lease in self.state.leases().values() {
            if lease.status != LeaseStatus::Active {
                continue;
            }
            let found = statement
                .query_row(params![lease.lease_id], |row| row.get::<_, i64>(0))
                .optional()?;
            if let Some(rowid) = found {
                grants.insert(lease.lease_id.clone(), u64::try_from(rowid)?);
            }
        }
        Ok(grants)
    }

    fn refused_receipts(
        &self,
        kind: &str,
        window: i64,
        page: i64,
    ) -> StoreResult<Vec<DenialRecord>> {
        let mut statement = self.connection.prepare(
            r#"SELECT command_json, outcome_json, request_id, rowid FROM receipts
             WHERE rowid > (SELECT coalesce(max(rowid), 0) FROM receipts) - ?1
               AND outcome_json LIKE '{"type":"' || ?3 || '"%'
               AND json_extract(outcome_json, '$.type') = ?3
             ORDER BY rowid DESC LIMIT ?2"#,
        )?;
        let mut later = self.connection.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE request_id = ?1
               OR (request_id = ?2
                   AND json_extract(command_json, '$.result') != 'refused_conflict'))",
        )?;
        let mut rows = statement.query(params![window, page, kind])?;
        let mut conflicts = Vec::new();
        while let Some(row) = rows.next()? {
            let first = row.get::<_, String>(2)?;
            let waited: bool = later.query_row(
                params![
                    crate::ids::admission_id(&first),
                    crate::ids::record_id(&first)
                ],
                |found| found.get(0),
            )?;
            if waited {
                continue;
            }
            // A receipt this build cannot read is no denial it can show.
            let (Ok(command), Ok(outcome)) = (
                serde_json::from_str::<Command>(&row.get::<_, String>(0)?),
                serde_json::from_str::<Outcome>(&row.get::<_, String>(1)?),
            ) else {
                continue;
            };
            let (Command::Admit {
                session_id, paths, ..
            }
            | Command::AdmitTool {
                session_id, paths, ..
            }) = command
            else {
                continue;
            };
            let (holders, semantic) = match outcome {
                Outcome::Conflict { holders, .. } => (
                    holders
                        .into_iter()
                        .map(|holder| holder.session_id)
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                    None,
                ),
                Outcome::SemanticConflict {
                    holder_session_id,
                    symbol,
                    edge,
                    holder_scope,
                    requested_scope,
                    retry_after_ms,
                    ..
                } => (
                    vec![holder_session_id],
                    Some(langspan_core::SemanticDenial {
                        symbol,
                        edge,
                        holder_scope,
                        requested_scope,
                        retry_after_ms,
                    }),
                ),
                _ => continue,
            };
            conflicts.push(DenialRecord {
                session_id,
                paths,
                holders,
                at_ms: None,
                generation: None,
                semantic,
                receipt: Some(u64::try_from(row.get::<_, i64>(3)?)?),
            });
        }
        Ok(conflicts)
    }

    /// The daily account of the newest `TODAY_EVENTS` events at most.
    pub fn today(
        &self,
        workspace_id: Option<&str>,
        from_ms: u64,
        wall_ms: u64,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        self.daily(workspace_id, from_ms, wall_ms, now_ms, |query| {
            let mut today = langspan_core::today(&self.state, query);
            today.shrink_until(|today| fits(today, PAGE_BUDGET_BYTES));
            Ok(Outcome::Today { today })
        })
    }

    pub(super) fn daily(
        &self,
        workspace_id: Option<&str>,
        from_ms: u64,
        wall_ms: u64,
        now_ms: u64,
        derive: impl FnOnce(&TodayQuery) -> StoreResult<Outcome>,
    ) -> StoreResult<Outcome> {
        if let Some(refused) = self.refused_window(workspace_id, from_ms, wall_ms) {
            return Ok(refused);
        }
        let mut newest = self.newest.borrow_mut();
        let events = newest.read(&self.connection, self.today_events)?;
        let (anchor, earlier) = Self::before_events(&self.connection, events)?;
        let retained_from_ms = retention::since_ms(&self.connection)?;
        let query = TodayQuery {
            workspace_id,
            window: TodayWindow {
                from_ms,
                to_ms: wall_ms,
            },
            events,
            anchor,
            earlier,
            retained_from_ms,
            now_ms,
        };
        derive(&query)
    }

    /// Why a window of the event log cannot be read: an unknown workspace,
    /// or a start after now.
    fn refused_window(
        &self,
        workspace_id: Option<&str>,
        from_ms: u64,
        wall_ms: u64,
    ) -> Option<Outcome> {
        if let Some(workspace_id) = workspace_id
            && !self.state.workspaces().contains_key(workspace_id)
        {
            return Some(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            });
        }
        (from_ms > wall_ms.max(wall_now_ms())).then(|| Outcome::Error {
            code: "invalid_window".into(),
            message: "the window starts after now; give a --since time in the past".into(),
        })
    }

    /// What happened in a workspace since the point a recap asked for
    /// (roadmap C10), from the newest `SINCE_EVENTS` events; `None` when it
    /// asked for none.
    pub(super) fn since(&self, recap: &Command) -> StoreResult<Option<langspan_core::Since>> {
        let Command::Recap {
            workspace_id,
            since: Some(from),
            ..
        } = recap
        else {
            return Ok(None);
        };
        let (events, anchor, earlier) =
            Self::newest_events(&self.connection, langspan_core::SINCE_EVENTS)?;
        let query = langspan_core::SinceQuery {
            workspace_id,
            from: *from,
            events: &events,
            anchor,
            earlier,
            retained_from_ms: retention::since_ms(&self.connection)?,
            wall_now_ms: self.anchored_now_ms(),
        };
        Ok(langspan_core::since(&self.state, &query))
    }

    /// The newest `limit` events, oldest first (`UNREAD` ones only hold their
    /// place), the anchor before them and whether older events exist.
    pub(super) fn newest_events(
        connection: &Connection,
        limit: usize,
    ) -> StoreResult<(Vec<RecordedEvent>, Option<ClockAnchor>, bool)> {
        let events = Self::events_after(connection, 0, limit)?;
        let (anchor, earlier) = Self::before_events(connection, &events)?;
        Ok((events, anchor, earlier))
    }

    fn events_after(
        connection: &Connection,
        seq: u64,
        limit: usize,
    ) -> StoreResult<Vec<RecordedEvent>> {
        let snapshot_seq = retention::compacted_seq(connection)?;
        let cutoff_ms = retention::since_ms(connection)?.unwrap_or(0);
        let mut statement = connection.prepare(&format!(
            "SELECT seq, event_json FROM events WHERE seq > ?4 AND {} ORDER BY seq DESC LIMIT ?1",
            retention::LEFT
        ))?;
        let mut rows = statement.query([
            i64::try_from(limit)?,
            i64::try_from(snapshot_seq)?,
            i64::try_from(cutoff_ms).unwrap_or(i64::MAX),
            i64::try_from(seq)?,
        ])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json = row.get_ref(1)?.as_str()?;
            events.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: if UNREAD.iter().any(|kind| json.starts_with(kind)) {
                    Event::ScanCoverageObserved {
                        workspace_id: String::new(),
                        coverage: None,
                    }
                } else {
                    serde_json::from_str(json)?
                },
            });
        }
        events.reverse();
        Ok(events)
    }

    fn before_events(
        connection: &Connection,
        events: &[RecordedEvent],
    ) -> StoreResult<(Option<ClockAnchor>, bool)> {
        let first = events.first().map_or(0, |recorded| recorded.seq);
        let first = i64::try_from(first)?;
        let snapshot_seq = i64::try_from(retention::compacted_seq(connection)?)?;
        let cutoff_ms = retention::since_ms(connection)?.unwrap_or(0);
        let earlier: bool = connection.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM events WHERE seq < ?1 AND {})",
                retention::LEFT
            ),
            [
                first,
                snapshot_seq,
                i64::try_from(cutoff_ms).unwrap_or(i64::MAX),
            ],
            |row| row.get(0),
        )?;
        let before: Option<String> = connection
            .query_row(ANCHOR_LOOKUP, [first], |row| row.get(0))
            .optional()?;
        let anchor = match before
            .map(|json| serde_json::from_str::<Event>(&json))
            .transpose()?
        {
            Some(Event::ClockAnchored { anchor }) => Some(anchor),
            _ => None,
        };
        Ok((anchor, earlier))
    }

    /// Just before sequence number `seq`: the sessions holding an intent,
    /// each with its intent's workspace, and each session's workspace, from
    /// the snapshot of the last compaction that removed events before it and
    /// the intent events, session registrations and workspace removals
    /// after it and before `seq`. At most `REPORT_HISTORY_EVENTS` of those
    /// are read, the newest: when more exist, the snapshot is not used and
    /// the third value says which sessions the events read made known, so a
    /// report's cost stays bounded however long the log grows.
    fn report_history_before(
        connection: &Connection,
        from: u64,
        budget: usize,
        seq: u64,
    ) -> StoreResult<ReportHistory> {
        let mut statement = connection.prepare_cached(INTENT_EVENTS_BEFORE)?;
        let mut rows = statement.query(params![
            i64::try_from(from)?,
            i64::try_from(seq)?,
            i64::try_from(budget + 1)?
        ])?;
        let mut newest_first = Vec::new();
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            newest_first.push(json);
        }
        let complete = newest_first.len() <= budget;
        newest_first.truncate(budget);
        let (mut open, mut members, mut known) = if !complete {
            (
                BTreeMap::new(),
                BTreeMap::new(),
                Some(langspan_core::ReportKnown::default()),
            )
        } else if from > 0 {
            let (snapshot, _) = retention::snapshot_at(connection, from)?.unwrap_or_default();
            (
                snapshot
                    .intents()
                    .iter()
                    .map(|(session, intent)| (session.clone(), intent.workspace_id.clone()))
                    .collect(),
                snapshot
                    .sessions()
                    .iter()
                    .map(|(id, session)| (id.to_string(), session.workspace_id.clone()))
                    .collect(),
                None,
            )
        } else {
            (BTreeMap::new(), BTreeMap::new(), None)
        };
        for json in newest_first.iter().rev() {
            let event = serde_json::from_str(json)?;
            langspan_core::open_intents(&mut open, &event);
            langspan_core::session_workspaces(&mut members, &event);
            if let Some(known) = known.as_mut() {
                langspan_core::known_sessions(known, &event);
            }
        }
        Ok((open, members, known))
    }

    /// The coordination report (roadmap H8, with H9's refusal outcomes):
    /// the newest `TODAY_EVENTS` events at most, placed in wall time as
    /// `today` places them, counted by the core. Reads only; it writes
    /// nothing and acknowledges no message.
    pub fn report(&self, workspace_id: &str, from_ms: u64, wall_ms: u64) -> StoreResult<Outcome> {
        if let Some(refused) = self.report_refused(workspace_id, from_ms, wall_ms) {
            return Ok(refused);
        }
        let limits = (self.today_events, self.report_history_events);
        Self::read_report(
            &self.connection,
            self.compacted_seq,
            limits,
            workspace_id,
            from_ms,
            wall_ms,
        )
    }

    /// Why a report of `workspace_id` from `from_ms` cannot be read, from
    /// the state; the daemon asks this before a reader reads it.
    pub(crate) fn report_refused(
        &self,
        workspace_id: &str,
        from_ms: u64,
        wall_ms: u64,
    ) -> Option<Outcome> {
        self.refused_window(Some(workspace_id), from_ms, wall_ms)
    }

    /// The report from the log on `connection`, compacted through
    /// `snapshot_seq`, reading at most `limits` (`today_events`, then
    /// the older history events folded): on the state owner's connection,
    /// or a [`super::ReportReader`]'s own (issue #581).
    pub(super) fn read_report(
        connection: &Connection,
        snapshot_seq: u64,
        (today_events, history_events): (usize, usize),
        workspace_id: &str,
        from_ms: u64,
        wall_ms: u64,
    ) -> StoreResult<Outcome> {
        let retained_from_ms = retention::since_ms(connection)?;
        let (events, anchor, earlier) = Self::newest_events(connection, today_events)?;
        let (open_intents, session_workspaces, known) = Self::report_history_before(
            connection,
            snapshot_seq,
            history_events,
            events.first().map_or(0, |first| first.seq),
        )?;
        let mut report = langspan_core::report(&ReportQuery {
            workspace_id,
            window: TodayWindow {
                from_ms,
                to_ms: wall_ms,
            },
            events: &events,
            anchor,
            earlier,
            retained_from_ms,
            open_intents: &open_intents,
            session_workspaces: &session_workspaces,
            known: known.as_ref(),
            refusal_window_ms: refusal_window_ms(),
        });
        report.shrink_until(|report| fits(report, PAGE_BUDGET_BYTES));
        Ok(Outcome::Report { report })
    }

    /// The refusal count (H5): the newest `COUNT_REFUSALS` refusals at
    /// most, placed by their generation's anchor and counted by the core.
    /// Reads only; it writes nothing.
    pub fn count(&self, days: &[u64]) -> StoreResult<Outcome> {
        if let Err(message) = langspan_core::validate_count_days(days) {
            return Ok(Outcome::Error {
                code: "invalid_window".into(),
                message,
            });
        }
        let mut statement = self.connection.prepare(REFUSAL_ROWS)?;
        let mut rows = statement.query([i64::try_from(langspan_core::COUNT_REFUSALS)?])?;
        let mut refusals = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json: String = row.get(1)?;
            refusals.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: serde_json::from_str(&json)?,
            });
        }
        refusals.reverse();
        let earlier: bool = match refusals.first() {
            Some(first) => {
                self.connection
                    .query_row(REFUSAL_EARLIER, [i64::try_from(first.seq)?], |row| {
                        row.get(0)
                    })?
            }
            None => false,
        };
        let mut anchors = Vec::new();
        let mut statement = self.connection.prepare_cached(ANCHORS)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            if let Event::ClockAnchored { anchor } = serde_json::from_str(&json)? {
                anchors.push(anchor);
            }
        }
        let mut grants = self.connection.prepare(GRANTS_AFTER)?;
        let count = langspan_core::count_refusals(
            &langspan_core::CountQuery {
                days,
                refusals: &refusals,
                anchors: &anchors,
                earlier,
                retained_since_ms: retention::since_ms(&self.connection)?,
            },
            |session, workspace, after, paths| -> StoreResult<bool> {
                let mut rows =
                    grants.query(params![session, i64::try_from(after)?, RETRY_LOOKAHEAD])?;
                while let Some(row) = rows.next()? {
                    let json: String = row.get(0)?;
                    if let Event::LeaseGranted { lease } = serde_json::from_str(&json)? {
                        let mut granted: Vec<&String> = lease.paths.iter().collect();
                        granted.sort();
                        granted.dedup();
                        if lease.workspace_id == workspace
                            && granted
                                .iter()
                                .take(langspan_core::REFUSAL_PATHS)
                                .copied()
                                .eq(paths.iter())
                        {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            },
        )?;
        Ok(Outcome::Count { count })
    }

    /// A definition's history (roadmap D4): the newest `HISTORY_EVENTS`
    /// events of the kinds it reads before `before_seq`, the notes and
    /// messages after that point, and every generation's anchor, decided by
    /// the core. Reads only, through the `events_history` index, the
    /// forgettings of the notes read through `events_forgotten` and the
    /// withdrawals of the messages read through `events_retracted`, by note
    /// or message and not within a capped window; it writes nothing and
    /// delivers nothing.
    /// When the log holds older events than those read, the answer says
    /// `truncated` with a `next_seq` that reads on from there.
    pub fn history(
        &self,
        (workspace_id, name, path): (&str, &str, Option<&str>),
        limit: u32,
        before_seq: Option<u64>,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        let rows_of = |mut rows: rusqlite::Rows<'_>| -> StoreResult<Vec<RecordedEvent>> {
            let mut events = Vec::new();
            while let Some(row) = rows.next()? {
                let seq: i64 = row.get(0)?;
                let json: String = row.get(1)?;
                events.push(RecordedEvent {
                    seq: u64::try_from(seq)?,
                    event: serde_json::from_str(&json)?,
                });
            }
            Ok(events)
        };
        let read = |sql: &str, from: i64, count: usize| -> StoreResult<Vec<RecordedEvent>> {
            let mut statement = self.connection.prepare_cached(sql)?;
            rows_of(statement.query(params![from, i64::try_from(count)?])?)
        };
        let before = before_seq.map_or(i64::MAX, |seq| i64::try_from(seq).unwrap_or(i64::MAX));
        let mut events = read(HISTORY_BEFORE, before, HISTORY_EVENTS)?;
        let older = (events.len() == HISTORY_EVENTS)
            .then(|| events.last().map(|recorded| recorded.seq))
            .flatten();
        if before_seq.is_some() {
            events.extend(read(HISTORY_FOLLOWING, before, HISTORY_EVENTS)?);
        }
        let read_seqs: std::collections::BTreeSet<u64> =
            events.iter().map(|recorded| recorded.seq).collect();
        let notes: std::collections::BTreeSet<String> = events
            .iter()
            .filter_map(|recorded| match &recorded.event {
                Event::Remembered { note, .. } if note.workspace_id == workspace_id => {
                    Some(note.note_id.clone())
                }
                _ => None,
            })
            .collect();
        let mut statement = self.connection.prepare_cached(FORGETTING_LOOKUP)?;
        for note_id in &notes {
            let forgettings = rows_of(statement.query([note_id])?)?;
            events.extend(
                forgettings
                    .into_iter()
                    .filter(|recorded| !read_seqs.contains(&recorded.seq)),
            );
        }
        drop(statement);
        let messages: std::collections::BTreeSet<String> = events
            .iter()
            .filter_map(|recorded| match &recorded.event {
                Event::MessageSent { message, .. } if message.workspace_id == workspace_id => {
                    Some(message.message_id.clone())
                }
                _ => None,
            })
            .collect();
        let mut statement = self.connection.prepare_cached(RETRACTION_LOOKUP)?;
        for message_id in &messages {
            events.extend(rows_of(statement.query([message_id])?)?);
        }
        drop(statement);
        let mut statement = self.connection.prepare_cached(MOVES_LOOKUP)?;
        let moves = rows_of(statement.query([i64::try_from(HISTORY_MOVES)?])?)?;
        drop(statement);
        let mut anchors = Vec::new();
        let mut statement = self.connection.prepare_cached(ANCHORS)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            if let Event::ClockAnchored { anchor } = serde_json::from_str(&json)? {
                anchors.push(anchor);
            }
        }
        let query = HistoryQuery {
            workspace_id,
            name,
            path,
            limit,
            before_seq,
            events: &events,
            moves: &moves,
            anchors: &anchors,
            now_ms,
        };
        let mut history = match definition_history(&self.state, &query) {
            Ok(history) => history,
            Err(failure) => {
                return Ok(Outcome::Error {
                    code: failure.code,
                    message: failure.message,
                });
            }
        };
        if let (Some(oldest), false) = (older, history.truncated) {
            history.truncated = true;
            history.next_seq = Some(oldest);
        }
        history.shrink_until(|history| fits(history, HISTORY_BUDGET_BYTES));
        Ok(Outcome::History { history })
    }

    pub(super) fn changes(
        &self,
        workspace_id: &str,
        after: u64,
        limit: u32,
    ) -> StoreResult<Outcome> {
        if !self.state.workspaces().contains_key(workspace_id) {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "register this workspace before reading its changes".into(),
            });
        }
        if !(1..=1000).contains(&limit) {
            return Ok(Outcome::Error {
                code: "invalid_limit".into(),
                message: "change limit must be between 1 and 1000".into(),
            });
        }
        let summary: Option<String> = self
            .connection
            .query_row(
                "SELECT summary_json FROM git_snapshots WHERE workspace_id=?1",
                [workspace_id],
                |row| row.get(0),
            )
            .optional()?;
        let scan = summary
            .map(|json| self.rescans.get(workspace_id).cloned().unwrap_or(json))
            .map(|json| serde_json::from_str(&json))
            .transpose()?;
        let mut statement = self.connection.prepare(
            "SELECT seq,event_json FROM events
             WHERE json_extract(event_json,'$.type') IN ('disk_observed','branch_observed')
               AND (CASE WHEN json_valid(event_json) THEN json_extract(event_json,'$.observation.workspace_id') END)=?1 AND seq>?2
             ORDER BY seq LIMIT ?3"
        )?;
        let mut rows = statement.query(params![
            workspace_id,
            i64::try_from(after).unwrap_or(i64::MAX),
            i64::from(limit)
        ])?;
        let mut events = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json: String = row.get(1)?;
            if bytes + json.len() + 64 > 48 * 1024 {
                if events.is_empty() {
                    return Err("one observation exceeds the transport page budget".into());
                }
                break;
            }
            bytes += json.len() + 64;
            events.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: serde_json::from_str(&json)?,
            });
        }
        Ok(Outcome::Changes { events, scan })
    }
}
