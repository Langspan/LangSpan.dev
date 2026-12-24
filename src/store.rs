//! The daemon's single SQLite owner. The caller holds the lifetime OS lock.
//!
//! Decisions are applied to a private candidate state, persisted with their
//! receipts, and published only after commit. Receipts retain original outcomes;
//! replay validity is calculated from the current recovered state.

use faults::{FaultPoint, Faults, StoreEnv};
fn keeps_no_receipt(original: &Command, decision: &langspan_core::Decision) -> bool {
    decision.events.is_empty()
        && match original {
            Command::Brief { .. } => matches!(&decision.outcome, Outcome::Briefing { briefing }
                if briefing.messages.is_empty() && briefing.inflight.is_empty()),
            Command::SessionSeen { .. } | Command::ObserveNoteAnchors { .. } => true,
            Command::ObserveSessionLiveness { .. } | Command::ObserveScan { .. } => {
                !matches!(decision.outcome, Outcome::Error { .. })
            }
            _ => matches!(&decision.outcome, Outcome::Error { code, .. }
                if code == langspan_core::ErrorCode::StaleSession.as_str()),
        }
}

use crate::time::clock::UnixMs;
use langspan_core::{
    ClockAnchor, Command, Event, Outcome, Route, State, apply, decide, expiry_events, shrink_status,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const LOG_BYTES: i64 = 64 * 1024 * 1024;

/// The scan failure recorded when a workspace's root or Git directory now
/// names another checkout. Admission reads it back from the state.
pub const IDENTITY_CHANGED: &str =
    "Git identity changed since the previous scan; register the replacement as a new workspace";

/// The wall clock in Unix milliseconds; 0 if it reads before the epoch.
pub fn wall_now_ms() -> u64 {
    UnixMs::from_system_time(std::time::SystemTime::now()).as_millis()
}

/// A read answer's body stops before this many bytes, leaving the rest of
/// the 64 KiB frame for the envelope and JSON escaping of the envelope.
pub const PAGE_BUDGET_BYTES: usize = 48 * 1024;

/// The smallest status-records page a reader can ask for. It leaves room for
/// at least one part of a record however its text escapes, so every page
/// moves the cursor on.
pub const MIN_PAGE_BYTES: usize = 1024;

/// A history's answer stops before this many bytes: the MCP result carries
/// it twice, once escaped again as text, inside one 64 KiB frame.
pub(crate) const RECALL_BUDGET_BYTES: usize = 28 * 1024;

#[macro_use]
mod sql;
mod baseline;
pub mod chain;
mod collisions;
mod event_reader;
pub(crate) mod faults;
mod fit;
pub(crate) mod fixture_gate;
use fit::fits;
use fixture_gate::configured as configured_gate;
mod local_day;
mod messages;
mod paging;
mod reads;
pub mod rebuild;
mod replay;
pub(crate) mod retention;
mod scan;
#[cfg(test)]
mod sim_tests;
#[cfg(test)]
pub(crate) mod work;

pub(crate) use baseline::{Previous, VerifiedBaseline};
pub(crate) use event_reader::{Committed, EventReader};
pub(crate) use local_day::midnight_now_ms;
pub use paging::event_fits_page;
use paging::workspace_page;
pub(crate) use scan::bound_scan_coverage;
use sql::{GENERATION_MARKER_INDEX, RETRACTED_INDEX, SENT_INDEX};

/// The one store format this build reads and writes.
const SCHEMA_VERSION: i64 = 6;

/// The newest build that has opened the store (ADR 0038): one row, raised by
/// a later build and never lowered, so that an earlier build that cannot read
/// the store names the build that can.
const NEWEST_WRITER: &str = "CREATE TABLE newest_writer (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version TEXT NOT NULL
)";

/// The build that last wrote the store at `path`, or why this one refuses it.
pub(crate) fn last_writer(path: &Path) -> StoreResult<Option<Result<String, String>>> {
    chain::read_only(path, |connection| {
        match check_existing_store(connection, path) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(reason) => return Ok(Some(Err(reason.to_string()))),
        }
        let version = connection.query_row("SELECT version FROM newest_writer", [], |r| r.get(0));
        Ok(Some(Ok(version?)))
    })
}

fn move_aside(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.sqlite3");
    format!(
        "stop the daemon, move {} (and {name}-wal, {name}-shm if present) aside, and restart to start with an empty store (this discards coordination history)",
        path.display()
    )
}

/// Whether the file holds a store: `false` for one not written yet. A store
/// of any other format is refused as it is.
fn check_existing_store(connection: &Connection, path: &Path) -> StoreResult<bool> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match version {
        SCHEMA_VERSION => Ok(true),
        0 => {
            let tables: i64 = connection.query_row(
                "SELECT count(*) FROM sqlite_schema
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )?;
            if tables != 0 {
                return Err(
                    "unversioned database contains tables; refusing to reset history".into(),
                );
            }
            Ok(false)
        }
        _ => {
            let (writer, first) = if version > SCHEMA_VERSION {
                ("a newer", "start that newer LangSpan, or ")
            } else {
                ("an older", "")
            };
            Err(format!(
                "unsupported SQLite schema version {version}; expected {SCHEMA_VERSION}: {writer} LangSpan wrote this store; {first}{}",
                move_aside(path)
            )
            .into())
        }
    }
}

fn create_fresh_schema(connection: &mut Connection, build_version: &str) -> StoreResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute_batch(
        "CREATE TABLE events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            event_json TEXT NOT NULL,
            recorded_at_ms INTEGER,
            digest TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE receipts (
            request_id TEXT PRIMARY KEY NOT NULL,
            command_json TEXT NOT NULL,
            outcome_json TEXT NOT NULL,
            recorded_at_ms INTEGER,
            prepared_json TEXT,
            before_seq INTEGER,
            decided_at_ms INTEGER,
            event_count INTEGER
         );
         CREATE TABLE git_snapshots (
            workspace_id TEXT PRIMARY KEY NOT NULL,
            snapshot_json TEXT NOT NULL,
            summary_json TEXT NOT NULL
         );
         CREATE TABLE snapshots (
            seq INTEGER PRIMARY KEY NOT NULL,
            state_json TEXT NOT NULL,
            cutoff_ms INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL
         );
         CREATE TABLE chain_gaps (
            seq INTEGER PRIMARY KEY NOT NULL,
            from_digest TEXT NOT NULL,
            digest TEXT NOT NULL
         );
         CREATE INDEX observation_workspace_sequence ON events(
            CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.observation.workspace_id') END, seq
         );",
    )?;
    transaction.execute_batch(NEWEST_WRITER)?;
    transaction.execute(
        "INSERT INTO newest_writer (id, version) VALUES (1, ?1)",
        [build_version],
    )?;
    transaction.execute_batch(GENERATION_MARKER_INDEX)?;
    transaction.execute_batch(collisions::COLLISION_INDEX)?;
    transaction.execute_batch(SENT_INDEX)?;
    transaction.execute_batch(RETRACTED_INDEX)?;
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok(())
}

const MAX_VERSION_BYTES: usize = 64;

/// A release version's three numbers, at most `MAX_VERSION_BYTES` long;
/// `None` for anything else. A pre-release or build suffix is ignored.
fn release(version: &str) -> Option<[u64; 3]> {
    if version.len() > MAX_VERSION_BYTES {
        return None;
    }
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

pub type StoreResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// A response's `lease_valid`: for an outcome that names a lease, whether
/// that lease is active, of the current generation and unexpired at
/// `now_ms`; `None` for any other outcome.
pub(crate) fn lease_valid(state: &State, outcome: &Outcome, now_ms: u64) -> Option<bool> {
    let lease_id = match outcome {
        Outcome::Admitted { lease } => Some(&lease.lease_id),
        Outcome::Completed { lease_id } => Some(lease_id),
        Outcome::Observed { observation } => observation.lease_id.as_ref(),
        _ => None,
    };
    lease_id.map(|id| {
        state
            .leases()
            .get(id)
            .is_some_and(|lease| langspan_core::live_lease(state, lease, now_ms))
    })
}

#[derive(Debug, Clone)]
pub struct Execution {
    pub outcome: Outcome,
    pub replayed: bool,
    pub generation: u64,
    pub lease_valid: Option<bool>,
}

pub struct Store {
    connection: Connection,
    state: Arc<State>,
    /// The sequence through which a compaction removed events
    /// (`retention::compacted_seq`). Zero when none did.
    compacted_seq: u64,
    /// The events committed since the newest snapshot, counting those the
    /// start replayed; at `snapshot_every` the next commit writes one.
    since_snapshot: u64,
    /// `retention::SNAPSHOT_EVERY`, which a test lowers.
    snapshot_every: u64,
    /// The events the start replayed after the newest snapshot.
    replayed_at_open: u64,
    /// Wall-clock Unix milliseconds, stamped on every event and receipt so
    /// that retention can tell their age. Not the daemon's monotonic clock,
    /// which starts again at every boot.
    wall_ms: Box<dyn Fn() -> u64 + Send>,
    compaction_gate: Option<std::path::PathBuf>,
    /// When each workspace was last found as its stored scan has it: its scan
    /// summary, newer than the stored one only in its time.
    rescans: std::collections::HashMap<String, String>,
    scans: std::collections::HashMap<String, baseline::Previous>,
    /// The files no scan got to since a switch of the checkout they are in.
    behind: std::collections::HashMap<String, std::collections::BTreeSet<String>>,
    /// The daily compaction, while it is applied.
    deleting: Option<retention::Deleting>,
    /// The digest the next event chains from, or the rows still to chain
    /// (`chain`).
    head: String,
}

/// A check record written before check commands were redacted can still
/// hold a command line as typed. It is redacted wherever it is read back:
/// into state, into an event page and from a receipt.
fn redact_event(event: &mut Event) {
    if let Event::CheckRecorded { check, .. } = event {
        crate::text::redact::redact_check(check);
    }
}

/// `event` as it may be shown, with the JSON its page budget is measured by.
fn shown_event(mut event: Event, stored: String) -> StoreResult<(Event, String)> {
    if !matches!(event, Event::CheckRecorded { .. }) {
        return Ok((event, stored));
    }
    redact_event(&mut event);
    let json = serde_json::to_string(&event)?;
    Ok((event, json))
}

/// Error text when an event's shown JSON exceeds the event-page budget (S11).
const EVENT_TOO_LARGE_MESSAGE: &str =
    "the resulting event exceeds the event-page transport budget; send a smaller request";

/// The files of a large scan are in rows named after the workspace, a slash
/// and a number: no workspace has a slash in its name.
const FORGET_PARTS: &str = "DELETE FROM git_snapshots
     WHERE workspace_id > ?1 || '/' AND workspace_id < ?1 || '0'";

/// Returned by `Store::commit_with_snapshot` when any event's shown JSON
/// exceeds `paging::event_fits_page` (S11).
#[derive(Debug)]
struct EventTooLargeError;

impl std::fmt::Display for EventTooLargeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {EVENT_TOO_LARGE_MESSAGE}",
            langspan_core::ErrorCode::EventTooLarge.as_str()
        )
    }
}

impl std::error::Error for EventTooLargeError {}

/// Serializes `events` for storage and refuses any event whose shown JSON
/// exceeds `paging::event_fits_page` (S11) before any write occurs.
fn encode_events_for_commit(events: &[Event]) -> StoreResult<Vec<String>> {
    let mut encoded = Vec::with_capacity(events.len());
    for event in events {
        let stored = serde_json::to_string(event)?;
        let (_, json) = shown_event(event.clone(), stored.clone())?;
        if !paging::event_fits_page(json.len()) {
            return Err(Box::new(EventTooLargeError));
        }
        encoded.push(stored);
    }
    Ok(encoded)
}

impl Store {
    pub fn open(path: &Path) -> StoreResult<Self> {
        Self::open_with_wall_clock(path, Box::new(wall_now_ms))
    }

    /// Open with the wall clock that stamps records' ages for retention.
    pub fn open_with_wall_clock(
        path: &Path,
        wall_ms: Box<dyn Fn() -> u64 + Send>,
    ) -> StoreResult<Self> {
        Self::open_with(
            path,
            StoreEnv {
                wall_ms,
                faults: &faults::NoFaults,
                build_version: env!("CARGO_PKG_VERSION"),
            },
        )
    }

    pub(crate) fn open_with(path: &Path, env: StoreEnv<'_>) -> StoreResult<Self> {
        let StoreEnv {
            wall_ms,
            faults,
            build_version,
        } = env;
        if path.exists() {
            chain::read_untouched(path, |ro| check_existing_store(ro, path))?;
        }

        let mut connection = Connection::open(path)?;
        #[cfg(test)]
        work::count(&mut connection, path);
        connection.busy_timeout(Duration::from_millis(250))?;
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        let journal: String =
            connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(
                "SQLite WAL could not be enabled; use a supported file-backed database".into(),
            );
        }
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.pragma_update(None, "journal_size_limit", LOG_BYTES)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        faults.at(FaultPoint::AfterWal)?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            create_fresh_schema(&mut connection, build_version)?;
            faults.at(FaultPoint::AfterFreshSchema)?;
        }

        let (state, replayed_at_open) =
            Self::recover_as_newest_writer(&connection, path, build_version, faults)?;
        let compacted_seq = retention::compacted_seq(&connection)?;
        let head = chain::start(&connection)?;
        let generation = state
            .generation()
            .checked_add(1)
            .ok_or("authority generation exhausted; refusing to reuse a generation")?;
        let mut store = Self {
            connection,
            state: Arc::new(state),
            compacted_seq,
            since_snapshot: replayed_at_open,
            snapshot_every: retention::SNAPSHOT_EVERY,
            replayed_at_open,
            wall_ms,
            compaction_gate: configured_gate(path, "LANGSPAN_TEST_COMPACT_GATE", "compacting"),
            rescans: Default::default(),
            scans: Default::default(),
            behind: Default::default(),
            deleting: None,
            head,
        };
        let anchor = ClockAnchor {
            generation,
            clock_ms: crate::time::clock::now_ms(),
            wall_ms: (store.wall_ms)(),
        };
        faults.at(FaultPoint::BeforeBoot)?;
        store.commit(
            &[
                Event::Booted { generation },
                Event::ClockAnchored { anchor },
            ],
            None,
        )?;
        Ok(store)
    }

    /// Test hook for issue #1921: with `Some(events)`, write a snapshot that
    /// deletes nothing every `events` events instead of every
    /// `retention::SNAPSHOT_EVERY`, so a test can cross it. Returns how many
    /// events this store's start replayed after its newest snapshot.
    #[doc(hidden)]
    pub fn snapshot_hook(&mut self, every: Option<u64>) -> u64 {
        if let Some(events) = every {
            self.snapshot_every = events.max(1);
        }
        self.replayed_at_open
    }

    pub(crate) fn state_snapshot(&self) -> Arc<State> {
        Arc::clone(&self.state)
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn refresh(&mut self, now_ms: u64) -> StoreResult<()> {
        let events = expiry_events(&self.state, now_ms);
        if !events.is_empty() {
            self.commit(&events, None)?;
        }
        Ok(())
    }

    pub fn execute(
        &mut self,
        request_id: &str,
        original: &Command,
        prepared: &Command,
        now_ms: u64,
    ) -> StoreResult<Execution> {
        if let Some(refused) = crate::text::redact::refuse_secret(original) {
            return Ok(self.execution(refused, false, now_ms));
        }
        if let Some(replayed) = self.replay(request_id, original, now_ms)? {
            return Ok(replayed);
        }
        let outcome = match original.route() {
            Route::Read => {
                match langspan_core::decide(&self.state, prepared, request_id, now_ms).outcome {
                    Outcome::Status {
                        mut state,
                        summary: Some(mut summary),
                    } => {
                        shrink_status(&mut state, &mut summary, |state, summary| {
                            fits(&(state, summary), PAGE_BUDGET_BYTES)
                        });
                        Outcome::Status {
                            state,
                            summary: Some(summary),
                        }
                    }
                    Outcome::Dashboard { mut dashboard } => {
                        dashboard.denials = Some(self.denials(now_ms)?);
                        dashboard.collisions = self.collisions()?;
                        Outcome::Dashboard { dashboard }
                    }
                    Outcome::Workspaces { workspaces, next } => workspace_page(workspaces, next),
                    // Within the daemon's frame. The MCP result carries the
                    // answer twice, once escaped again as text, so the MCP
                    // adapter trims it once more against its encoded result.
                    Outcome::Recall { mut recall } => {
                        recall.shrink_until(|recall| fits(recall, RECALL_BUDGET_BYTES));
                        Outcome::Recall { recall }
                    }
                    outcome => outcome,
                }
            }
            Route::Store => self.stored(original, prepared, request_id, now_ms)?,
            Route::Decide | Route::Index | Route::Internal => {
                let mut decision = langspan_core::decide(&self.state, prepared, request_id, now_ms);
                self.name_handoff(&mut decision)?;
                if !keeps_no_receipt(original, &decision)
                    && let Err(error) = self.commit_receipted(
                        &decision.events,
                        Some((request_id, original, &decision.outcome)),
                        Some(replay::Settlement {
                            prepared,
                            decided_at_ms: now_ms,
                        }),
                        None,
                    )
                {
                    if error.is::<EventTooLargeError>() {
                        return Ok(self.execution(
                            Outcome::Error {
                                code: langspan_core::ErrorCode::EventTooLarge.into(),
                                message: EVENT_TOO_LARGE_MESSAGE.into(),
                            },
                            false,
                            now_ms,
                        ));
                    }
                    return Err(error);
                }
                decision.outcome
            }
        };
        Ok(self.execution(outcome, false, now_ms))
    }

    /// A command answered from the event log, not decided by the core.
    fn stored(
        &mut self,
        command: &Command,
        prepared: &Command,
        request_id: &str,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        if let Command::StateSummary { root, from_ms } = prepared {
            return self.state_summary(root.as_deref(), *from_ms, now_ms);
        }
        Ok(match command {
            Command::StatusRecords { after, page_bytes } => {
                self.status_page(after.as_deref(), *page_bytes)
            }
            Command::Events { after, limit } => self.events(*after, *limit)?,
            Command::Compact { keep_days, apply } => self.compact(*keep_days, *apply)?,
            Command::ShowMessage {
                workspace_id,
                message_id,
            } => self.show_message(workspace_id, message_id)?,
            Command::ConfirmMessageOutput { .. } => {
                let decision = self.message_output_decision(command, now_ms)?;
                self.commit(
                    &decision.events,
                    Some((request_id, command, &decision.outcome)),
                )?;
                decision.outcome
            }
            Command::RetractMessage { .. } => {
                let decision = self.retract_decision(command, request_id, now_ms)?;
                self.commit(
                    &decision.events,
                    Some((request_id, command, &decision.outcome)),
                )?;
                decision.outcome
            }
            Command::MessageStatus {
                workspace_id,
                from,
                message_id,
            } => {
                self.message_status(workspace_id, from.as_deref(), message_id.as_deref(), now_ms)?
            }
            Command::Changes {
                workspace_id,
                after,
                limit,
            } => self.changes(workspace_id, *after, *limit)?,
            _ => decide(&self.state, prepared, request_id, now_ms).outcome,
        })
    }

    fn execution(&self, outcome: Outcome, replayed: bool, now_ms: u64) -> Execution {
        Execution {
            lease_valid: lease_valid(&self.state, &outcome, now_ms),
            outcome,
            replayed,
            generation: self.state.generation(),
        }
    }

    fn commit(
        &mut self,
        events: &[Event],
        receipt: Option<(&str, &Command, &Outcome)>,
    ) -> StoreResult<()> {
        self.commit_with_snapshot(events, receipt, None)
    }

    fn commit_with_snapshot(
        &mut self,
        events: &[Event],
        receipt: Option<(&str, &Command, &Outcome)>,
        snapshot: Option<(&str, &baseline::Rows, &str)>,
    ) -> StoreResult<()> {
        self.commit_receipted(events, receipt, None, snapshot)
    }

    fn commit_receipted(
        &mut self,
        events: &[Event],
        receipt: Option<(&str, &Command, &Outcome)>,
        settlement: Option<replay::Settlement<'_>>,
        snapshot: Option<(&str, &baseline::Rows, &str)>,
    ) -> StoreResult<()> {
        let encoded = encode_events_for_commit(events)?;
        let mut next_state = Arc::clone(&self.state);
        for event in events {
            apply(Arc::make_mut(&mut next_state), event)?;
        }
        let recorded_at = i64::try_from((self.wall_ms)()).unwrap_or(i64::MAX);
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before_seq = match (receipt, &settlement) {
            (Some(_), Some(_)) => Some(replay::last_seq(&transaction)?),
            _ => None,
        };
        let mut head = self.head.clone();
        for (event, json) in events.iter().zip(&encoded) {
            head = chain::link(&head, json);
            transaction.execute(
                "INSERT INTO events(event_json, recorded_at_ms, digest) VALUES (?1, ?2, ?3)",
                params![json, recorded_at, head],
            )?;
            if let Event::WorkspaceMoved {
                workspace: langspan_core::Workspace { workspace_id, .. },
                ..
            }
            | Event::WorkspaceRemoved { workspace_id } = event
            {
                self.rescans.remove(workspace_id.as_str());
                self.scans.remove(workspace_id.as_str());
                self.behind.remove(workspace_id.as_str());
                transaction.execute(
                    "DELETE FROM git_snapshots WHERE workspace_id = ?1",
                    [workspace_id],
                )?;
                transaction.execute(FORGET_PARTS, [workspace_id])?;
            }
        }
        if let Some((request_id, command, outcome)) = receipt {
            if let Command::ConfirmMessageOutput { brief_id, .. } = command
                && matches!(outcome, Outcome::MessageOutputConfirmed { .. })
            {
                transaction.execute("DELETE FROM receipts WHERE request_id = ?1", [brief_id])?;
            }
            let command_json = serde_json::to_string(command)?;
            let [prepared, before_seq, decided_at_ms, event_count] = replay::settlement_values(
                settlement.as_ref().zip(before_seq),
                &command_json,
                events.len(),
            )?;
            transaction.execute(
                "INSERT INTO receipts(request_id, command_json, outcome_json, recorded_at_ms,
                                      prepared_json, before_seq, decided_at_ms, event_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    request_id,
                    command_json,
                    serde_json::to_string(outcome)?,
                    recorded_at,
                    prepared,
                    before_seq,
                    decided_at_ms,
                    event_count,
                ],
            )?;
        }
        if let Some((workspace_id, rows, summary_json)) = snapshot {
            self.rescans.remove(workspace_id);
            if rows.afresh {
                transaction.execute(FORGET_PARTS, [workspace_id])?;
            }
            let mut write = transaction.prepare_cached(
                "INSERT INTO git_snapshots(workspace_id,snapshot_json,summary_json) VALUES (?1,?2,?3)
                 ON CONFLICT(workspace_id) DO UPDATE SET snapshot_json=excluded.snapshot_json,summary_json=excluded.summary_json",
            )?;
            write.execute(params![workspace_id, rows.row, summary_json])?;
            for (part, files) in &rows.parts {
                write.execute(params![format!("{workspace_id}/{part}"), files, ""])?;
            }
        }
        transaction.commit()?;
        self.state = next_state;
        self.head = head;
        self.since_snapshot = self
            .since_snapshot
            .saturating_add(u64::try_from(events.len()).unwrap_or(u64::MAX));
        if self.since_snapshot >= self.snapshot_every {
            self.since_snapshot = 0;
            if let Err(error) = self.write_snapshot() {
                crate::text::log_line::log_json(&serde_json::json!({
                    "level": "warn",
                    "event": "snapshot_skipped",
                    "detail": format!("the snapshot was not written, and the next start replays the events instead: {error}"),
                }));
            }
        }
        Ok(())
    }

    /// `recover`, then record this build as the newest writer if it is. When
    /// a newer build wrote the store and this one cannot read it, the error
    /// is one line naming that build (ADR 0038).
    fn recover_as_newest_writer(
        connection: &Connection,
        path: &Path,
        build_version: &str,
        faults: &dyn Faults,
    ) -> StoreResult<(State, u64)> {
        let newest = connection
            .query_row("SELECT version FROM newest_writer", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .and_then(|version| release(&version));
        let this = release(build_version);
        let recovered = Self::recover(connection).map_err(|error| match (newest, this) {
            (Some(newer), Some(this)) if newer > this => {
                let [major, minor, patch] = newer;
                let newer = format!("{major}.{minor}.{patch}");
                format!(
                    "this store was last written by LangSpan {newer} and holds records this build ({}) cannot read; start LangSpan {newer} or later, or {}",
                    build_version,
                    move_aside(path)
                )
                .into()
            }
            _ => error,
        })?;
        if this > newest {
            connection.execute(
                "INSERT INTO newest_writer (id, version) VALUES (1, ?1)
                 ON CONFLICT (id) DO UPDATE SET version = excluded.version",
                [build_version],
            )?;
        }
        faults.at(FaultPoint::AfterNewestWriter)?;
        Ok(recovered)
    }

    /// The state the newest snapshot and the events after it give, and how
    /// many events were replayed. Receipts are not read: they only answer
    /// retries, and a retry of one this build cannot read is settled then
    /// (`replay`). The coordinator counts those once it answers.
    fn recover(connection: &Connection) -> StoreResult<(State, u64)> {
        let (mut state, snapshot_seq) = retention::snapshot(connection)?;
        let mut replayed = 0u64;
        retention::replay_after(connection, &mut state, snapshot_seq, None, |_, _| {
            replayed += 1;
            Ok(())
        })?;
        Ok((state, replayed))
    }
}

#[cfg(test)]
mod tests {
    use super::sql::*;
    use super::*;

    /// The line journal is synced as this store is (ADR 0026): a stronger
    /// setting here asks for one there.
    #[test]
    fn a_commit_is_synced_by_fsync_alone() {
        let path = std::env::temp_dir().join(format!(
            "langspan-store-sync-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&path).unwrap();
        let store = Store::open(&path.join("state.sqlite")).unwrap();
        let set = |name: &str| -> i64 {
            store
                .connection
                .pragma_query_value(None, name, |row| row.get(0))
                .unwrap()
        };
        assert_eq!(
            [
                set("synchronous"),
                set("fullfsync"),
                set("checkpoint_fullfsync")
            ],
            [2, 0, 0]
        );
        drop(store);
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_write_copies_only_the_part_of_the_state_it_changes() {
        let path = std::env::temp_dir().join(format!("langspan-parts-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let mut store = Store::open(&path.join("state.sqlite")).unwrap();
        let register = |id: &str| Command::WorkspaceRegister {
            workspace_id: id.into(),
            root: format!("/{id}"),
        };
        store
            .execute("w1", &register("w1"), &register("w1"), 1)
            .unwrap();
        let session = Command::SessionRegister {
            session_id: "codex.s1".into(),
            workspace_id: "w1".into(),
            parent: None,
            headless: false,
        };
        store.execute("s1", &session, &session, 1).unwrap();
        let before = store.state_snapshot();
        store
            .execute("w2", &register("w2"), &register("w2"), 2)
            .unwrap();
        let after = store.state();
        assert_eq!(
            (before.workspaces().len(), after.workspaces().len()),
            (1, 2)
        );
        assert!(std::ptr::eq(before.sessions(), after.sessions()));
        assert!(std::ptr::eq(before.leases(), after.leases()));
        drop(store);
        std::fs::remove_dir_all(&path).unwrap();
    }

    /// The lookups of one message, made in the daemon's request handler,
    /// use their partial indexes.
    #[test]
    fn the_request_lookups_read_their_indexes() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-lookup-plan-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let store = Store::open(&directory.join("state.sqlite")).unwrap();
        let plan = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> Vec<String> {
            store
                .connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(params, |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let sent = plan(SENT_MESSAGE, &[&"work", &"m-1"]);
        let newest = plan(SENT_WHERE, &[&"work", &"$.message.from", &"alice"]);
        let retracted = plan(RETRACTED_AFTER, &[&1i64, &"work", &"m-1"]);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        for (steps, index) in [
            (&sent, "events_sent"),
            (&newest, "events_sent"),
            (&retracted, "events_retracted"),
        ] {
            assert!(steps.iter().any(|step| step.contains(index)), "{steps:?}");
        }
    }

    #[test]
    fn fresh_schema_creation_records_its_writer_in_the_same_transaction() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-b2-fresh-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("state.sqlite3");
        {
            let mut conn = Connection::open(&path).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
                .unwrap();
            create_fresh_schema(&mut conn, env!("CARGO_PKG_VERSION")).unwrap();
            let newest: Option<String> = conn
                .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
                .optional()
                .unwrap();
            assert_eq!(newest.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        }
        let store = Store::open(&path).expect("store created by create_fresh_schema must reopen");
        assert_eq!(store.state().generation(), 1);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn fresh_schema_creation_is_atomic_when_interrupted_partway() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-b2-atomic-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("state.sqlite3");
        {
            let mut conn = Connection::open(&path).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
                .unwrap();
            conn.execute_batch("CREATE TABLE newest_writer (id INTEGER)")
                .unwrap();
            let err = create_fresh_schema(&mut conn, env!("CARGO_PKG_VERSION"))
                .expect_err("create_fresh_schema must fail when a table is already there");
            assert!(
                err.to_string().contains("newest_writer already exists"),
                "{err}"
            );
            let version: i64 = conn
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, 0, "user_version must roll back to 0");
            let events_exists = conn
                .query_row(
                    "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'events'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .unwrap()
                .is_some();
            assert!(!events_exists, "events table must roll back");
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn an_at_next_build_reopens_the_store_it_created() {
        for build_version in [
            "0.70.1-next.20261210153000.ab12cd3",
            "0.70.1-next.20261210153000.g1234567",
        ] {
            let directory = std::env::temp_dir().join(format!(
                "langspan-at-next-{}-{}-{}",
                build_version.len(),
                std::process::id(),
                wall_now_ms()
            ));
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join("state.sqlite3");
            let open = || {
                Store::open_with(
                    &path,
                    StoreEnv {
                        wall_ms: Box::new(|| 1_000),
                        faults: &faults::NoFaults,
                        build_version,
                    },
                )
            };
            drop(open().expect("a fresh store opens"));
            let reopened = open().unwrap_or_else(|error| {
                panic!("{build_version} must reopen its own store: {error}")
            });
            assert_eq!(reopened.state().generation(), 2, "{build_version}");
            drop(reopened);
            let newest: String = Connection::open(&path)
                .unwrap()
                .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
                .unwrap();
            assert_eq!(newest, build_version);
            assert_eq!(release(build_version), Some([0, 70, 1]));
            std::fs::remove_dir_all(&directory).unwrap();
        }
    }

    #[test]
    fn release_refuses_a_version_past_the_bound() {
        let at_bound = format!("0.56.1-{}", "a".repeat(MAX_VERSION_BYTES - 7));
        assert_eq!(at_bound.len(), MAX_VERSION_BYTES);
        assert_eq!(release(&at_bound), Some([0, 56, 1]));
        assert_eq!(release(&format!("{at_bound}a")), None);
    }

    /// A refusal is kept as a receipt alone: there is no state to copy.
    #[test]
    fn a_commit_without_events_keeps_the_same_state() {
        let directory =
            std::env::temp_dir().join(format!("langspan-eventless-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let before = Arc::clone(&store.state);
        let command = Command::SessionEnd {
            session_id: "nobody".into(),
        };
        let refused = store.execute("end", &command, &command, 1).unwrap();
        assert!(matches!(refused.outcome, Outcome::Error { .. }));
        assert!(
            store
                .execute("end", &command, &command, 1)
                .unwrap()
                .replayed
        );
        assert!(Arc::ptr_eq(&before, &store.state));
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
