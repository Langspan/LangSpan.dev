//! The daemon's single SQLite owner. The caller holds the lifetime OS lock.
//!
//! Decisions are applied to a private candidate state, persisted with their
//! receipts, and published only after commit. Receipts retain original outcomes;
//! replay validity is calculated from the current recovered state.

use crate::time::clock::{BootMs, UnixMs};
use faults::{FaultPoint, Faults, StoreEnv};
/// An observation that changed nothing keeps no receipt; a refused
/// liveness reading or scan keeps one, so its refusal can be read back.
fn keeps_no_receipt(original: &Command, decision: &langspan_core::Decision) -> bool {
    decision.events.is_empty()
        && match original {
            Command::SessionSeen { .. }
            | Command::BetweenSteps { .. }
            | Command::ObserveNoteAnchors { .. } => true,
            Command::ObserveSessionLiveness { .. } | Command::ObserveScan { .. } => {
                !matches!(decision.outcome, Outcome::Error { .. })
            }
            _ => false,
        }
}

#[cfg(test)]
use langspan_core::LeaseStatus;
use langspan_core::{
    ClockAnchor, Command, Event, Outcome, Route, State, TODAY_EVENTS, apply, decide, expiry_events,
    shrink_status,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, types::Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The scan failure recorded when a workspace's root or Git directory now
/// names another checkout. Admission reads it back from the state.
pub const IDENTITY_CHANGED: &str =
    "Git identity changed since the previous scan; register the replacement as a new workspace";

/// The wall clock in Unix milliseconds; 0 if it reads before the epoch.
pub fn wall_now_ms() -> u64 {
    UnixMs::from_system_time(std::time::SystemTime::now()).as_millis()
}

pub(crate) fn anchored_now_ms(anchor: Option<ClockAnchor>) -> u64 {
    anchor.map_or_else(wall_now_ms, |anchor| {
        UnixMs::from_anchor(anchor, BootMs::now()).as_millis()
    })
}

/// A read answer's body stops before this many bytes, leaving the rest of
/// the 64 KiB frame for the envelope and JSON escaping of the envelope.
pub const PAGE_BUDGET_BYTES: usize = 48 * 1024;

/// The smallest status-records page a reader can ask for. It leaves room for
/// at least one part of a record however its text escapes, so every page
/// moves the cursor on.
pub const MIN_PAGE_BYTES: usize = 1024;

/// A session's admissions a retry is looked for in, after a refusal: it
/// may run other edits of the same reply first.
pub const RETRY_LOOKAHEAD: u32 = 16;
/// A history's answer stops before this many bytes: the MCP result carries
/// it twice, once escaped again as text, inside one 64 KiB frame.
pub const HISTORY_BUDGET_BYTES: usize = 28 * 1024;

#[macro_use]
mod sql;
pub mod chain;
mod collisions;
mod conflict_receipts;
mod event_reader;
pub(crate) mod faults;
mod fit;
#[cfg(unix)]
pub(crate) mod fixture_gate;
use fit::fits;
#[cfg(unix)]
use fixture_gate::configured as configured_gate;
mod git_trouble;
pub(crate) mod land_queue;
mod messages;
mod paging;
mod reads;
pub mod rebuild;
mod replay;
mod report_reader;
pub(crate) mod retention;
mod scan;
mod semantic;
pub(crate) use semantic::SemanticFacts;
#[cfg(test)]
mod sim_tests;
mod usage;
#[cfg(test)]
pub(crate) mod work;

pub(crate) use event_reader::{Committed, EventReader};
pub use paging::event_fits_page;
use paging::workspace_page;
pub use report_reader::ReportReader;
pub(crate) use scan::{VerifiedBaseline, bound_scan_coverage};
use sql::{
    COUNT_INDEXES, FORGOTTEN_INDEX, GENERATION_MARKER_INDEX, HISTORY_INDEX, INTENT_EVENT_INDEX,
    MOVES_INDEX, RETRACTED_INDEX,
};

/// The SQLite schema marker this build writes.
const SCHEMA_VERSION: i64 = 4;

const MIN_COMPATIBLE_STORE: [u64; 3] = [0, 53, 0];
const MIN_COMPATIBLE_STORE_TEXT: &str = "0.53.0";

pub(crate) const OLDEST_WRITER_UNKNOWN: &str = "unknown, before 0.55";

/// The newest build that has opened the store (ADR 0038): one row, raised by
/// a later build and never lowered, so that an earlier build that cannot read
/// the store names the build that can. A table, not a schema change: builds
/// without it ignore it.
const NEWEST_WRITER: &str = "CREATE TABLE IF NOT EXISTS newest_writer (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version TEXT NOT NULL
)";

const OLDEST_WRITER: &str = "CREATE TABLE IF NOT EXISTS oldest_writer (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version TEXT NOT NULL
)";

pub(crate) enum StoreWriters {
    Compatible {
        oldest: Option<String>,
        newest: String,
    },
    Unsupported(String),
}

fn value_label(value: Value) -> String {
    match value {
        Value::Text(text) => text,
        Value::Null => "NULL".into(),
        Value::Integer(n) => n.to_string(),
        Value::Real(f) => f.to_string(),
        Value::Blob(bytes) => format!("blob({} bytes)", bytes.len()),
    }
}

pub(crate) fn inspect_store_writers(path: &Path) -> StoreResult<Option<StoreWriters>> {
    chain::read_only(path, |connection| {
        let newest = match check_existing_store(connection, path) {
            Ok(Some(newest)) => newest,
            Ok(None) => return Ok(None),
            Err(reason) => return Ok(Some(StoreWriters::Unsupported(reason.to_string()))),
        };
        let has_oldest = connection
            .query_row(
                "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'oldest_writer'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        let oldest = if has_oldest {
            connection
                .query_row("SELECT version FROM oldest_writer", [], |row| {
                    row.get::<_, Value>(0)
                })
                .optional()?
                .map(value_label)
        } else {
            None
        };
        Ok(Some(StoreWriters::Compatible { oldest, newest }))
    })
}

fn store_file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.sqlite3")
}

fn refuse_older_store(written: &str, path: &Path) -> Box<dyn std::error::Error + Send + Sync> {
    let name = store_file_name(path);
    format!(
        "this store was last written by {written}; LangSpan >= {MIN_COMPATIBLE_STORE_TEXT} can no longer upgrade stores written before {MIN_COMPATIBLE_STORE_TEXT}; stop the daemon, move {} (and {name}-wal, {name}-shm if present) aside, and restart to start with an empty store",
        path.display()
    )
    .into()
}

fn check_upgrade_floor(connection: &Connection, version: i64, path: &Path) -> StoreResult<String> {
    if version < SCHEMA_VERSION {
        return Err(refuse_older_store(
            &format!("LangSpan < 0.2.0 (schema version {version})"),
            path,
        ));
    }
    let has_table = connection
        .query_row(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'newest_writer'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if !has_table {
        return Err(refuse_older_store(
            "LangSpan < 0.6.0 (no newest_writer recorded)",
            path,
        ));
    }
    let recorded: Option<Value> = connection
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .optional()?;
    let Some(recorded) = recorded else {
        return Err(refuse_older_store(
            "LangSpan < 0.6.0 (no newest_writer recorded)",
            path,
        ));
    };
    let recorded = match recorded {
        Value::Text(text) => text,
        other => {
            return Err(refuse_older_store(
                &format!("an unrecognized LangSpan version ({})", value_label(other)),
                path,
            ));
        }
    };
    match release(&recorded) {
        Some(written) if written >= MIN_COMPATIBLE_STORE => {}
        Some(_) => return Err(refuse_older_store(&format!("LangSpan {recorded}"), path)),
        None => {
            return Err(refuse_older_store(
                &format!("an unrecognized LangSpan version ({recorded:?})"),
                path,
            ));
        }
    }
    let has_digest = connection
        .query_row(
            "SELECT 1 FROM pragma_table_info('events') WHERE name = 'digest'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    let has_chain_gaps = connection
        .query_row(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'chain_gaps'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if !has_digest || !has_chain_gaps {
        return Err(refuse_older_store(
            &format!("LangSpan {recorded} (upgrade to 0.53 did not finish)"),
            path,
        ));
    }
    Ok(recorded)
}

fn check_existing_store(connection: &Connection, path: &Path) -> StoreResult<Option<String>> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !(0..=SCHEMA_VERSION).contains(&version) {
        return Err(format!(
            "unsupported SQLite schema version {version}; expected at most {SCHEMA_VERSION}"
        )
        .into());
    }
    if version == 0 {
        let tables: i64 = connection.query_row(
            "SELECT count(*) FROM sqlite_schema
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )?;
        if tables != 0 {
            return Err("unversioned database contains tables; refusing to reset history".into());
        }
        return Ok(None);
    }
    check_upgrade_floor(connection, version, path).map(Some)
}

fn create_fresh_schema(connection: &mut Connection, build_version: &str) -> StoreResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute_batch(
        "CREATE TABLE events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            event_json TEXT NOT NULL,
            recorded_at_ms INTEGER,
            digest TEXT
         );
         CREATE TABLE receipts (
            request_id TEXT PRIMARY KEY NOT NULL,
            command_json TEXT NOT NULL,
            outcome_json TEXT NOT NULL,
            recorded_at_ms INTEGER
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
    transaction.execute_batch(OLDEST_WRITER)?;
    transaction.execute(
        "INSERT INTO newest_writer (id, version) VALUES (1, ?1)",
        [build_version],
    )?;
    transaction.execute(
        "INSERT INTO oldest_writer (id, version) VALUES (1, ?1)",
        [build_version],
    )?;
    transaction.execute_batch(GENERATION_MARKER_INDEX)?;
    transaction.execute_batch(INTENT_EVENT_INDEX)?;
    transaction.execute_batch(COUNT_INDEXES)?;
    transaction.execute_batch(git_trouble::GIT_TROUBLE_INDEX)?;
    transaction.execute_batch(collisions::COLLISION_INDEX)?;
    transaction.execute_batch(HISTORY_INDEX)?;
    transaction.execute_batch(FORGOTTEN_INDEX)?;
    transaction.execute_batch(RETRACTED_INDEX)?;
    transaction.execute_batch(MOVES_INDEX)?;
    transaction.execute_batch(usage::USAGE_INDEX)?;
    transaction.execute_batch("PRAGMA user_version = 4;")?;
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

/// The events that start `generation`: `booted`, the SHA-256 of the conflict
/// table that decides its stale writes (ADR 0043), and its clock anchor. The
/// coordinator does not start with a table it cannot check.
fn boot_events(generation: u64, anchor: ClockAnchor) -> StoreResult<[Event; 3]> {
    langspan_core::ConflictTable::shipped()?;
    let table = crate::ids::sha256::digest(langspan_core::CONFLICT_TABLE.as_bytes());
    Ok([
        Event::Booted { generation },
        Event::ConflictTableLoaded {
            sha256: crate::ids::sha256::hex(&table),
        },
        Event::ClockAnchored { anchor },
    ])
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
    pub(crate) semantic_facts: Option<Box<dyn SemanticFacts>>,
    pub(crate) semantic_blocking: bool,
    semantic_claims: langspan_core::SemanticClaims,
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
    #[cfg(unix)]
    compaction_gate: Option<std::path::PathBuf>,
    tap: Option<Tap>,
    /// When each workspace was last found as its stored scan has it: its scan
    /// summary, newer than the stored one only in its time.
    rescans: std::collections::HashMap<String, String>,
    /// The daily compaction, while it is applied.
    deleting: Option<retention::Deleting>,
    /// The digest the next event chains from, or the rows still to chain
    /// (`chain`).
    head: chain::Head,
    /// The newest events `today` and `report` read: `TODAY_EVENTS`, which
    /// a test lowers to cross it with a short log.
    today_events: usize,
    /// The older intent and registration events a report folds at most:
    /// `REPORT_HISTORY_EVENTS`, which a test lowers likewise.
    report_history_events: usize,
}

/// Events committed since the tap was last drained that its filter keeps,
/// at most `TAP_LIMIT`: a consumer reads facts already recorded, after they
/// are durable, and never changes what is committed.
struct Tap {
    keep: fn(&Event) -> bool,
    events: Vec<Event>,
}

/// The most events a tap holds between drains; later ones are not kept.
const TAP_LIMIT: usize = 64;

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
        let journal: String =
            connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(
                "SQLite WAL could not be enabled; use a supported file-backed database".into(),
            );
        }
        connection.pragma_update(None, "synchronous", "FULL")?;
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
        replay::add_settlement_columns(&connection)?;
        conflict_receipts::index(&connection)?;
        let head = chain::start(&connection)?;
        let generation = state
            .generation()
            .checked_add(1)
            .ok_or("authority generation exhausted; refusing to reuse a generation")?;
        let mut store = Self {
            semantic_facts: Default::default(),
            semantic_blocking: false,
            semantic_claims: Default::default(),
            connection,
            state: Arc::new(state),
            compacted_seq,
            since_snapshot: replayed_at_open,
            snapshot_every: retention::SNAPSHOT_EVERY,
            replayed_at_open,
            wall_ms,
            #[cfg(unix)]
            compaction_gate: configured_gate(path, "LANGSPAN_TEST_COMPACT_GATE", "compacting"),
            tap: None,
            rescans: Default::default(),
            deleting: None,
            head,
            today_events: TODAY_EVENTS,
            report_history_events: langspan_core::REPORT_HISTORY_EVENTS,
        };
        let anchor = ClockAnchor {
            generation,
            clock_ms: crate::time::clock::now_ms(),
            wall_ms: (store.wall_ms)(),
        };
        faults.at(FaultPoint::BeforeBoot)?;
        store.commit(&boot_events(generation, anchor)?, None)?;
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

    pub(crate) fn anchored_now_ms(&self) -> u64 {
        anchored_now_ms(self.state.clock_anchor())
    }

    /// From now on, keep each committed event `keep` accepts, for
    /// `take_tapped`. Events replayed when the store opened are not kept.
    pub fn tap(&mut self, keep: fn(&Event) -> bool) {
        self.tap = Some(Tap {
            keep,
            events: Vec::new(),
        });
    }

    /// The events kept since the last call, oldest first.
    pub fn take_tapped(&mut self) -> Vec<Event> {
        self.tap
            .as_mut()
            .map(|tap| std::mem::take(&mut tap.events))
            .unwrap_or_default()
    }

    pub fn refresh(&mut self, now_ms: u64) -> StoreResult<()> {
        let events = expiry_events(&self.state, now_ms);
        if !events.is_empty() {
            self.commit(&events, None)?;
        }
        Ok(())
    }

    /// The coordinator's work between requests: [`Self::refresh`], then one
    /// batch of the rows that wait to be chained, if any.
    pub fn maintain(&mut self, now_ms: u64) -> StoreResult<()> {
        self.refresh(now_ms)?;
        self.chain_step().map(drop)
    }

    /// How long the coordinator may wait for a request before it calls
    /// [`Self::maintain`] again: not at all while rows wait to be chained,
    /// unless the last batch failed, briefly while a compaction is applied, so
    /// that requests come between its slices, and `idle` otherwise.
    pub(crate) fn maintenance_wait(&self, idle: Duration) -> Duration {
        match &self.head {
            chain::Head::Pending(backfill) if !backfill.failed => Duration::ZERO,
            _ if self.deleting.is_some() => idle.min(Duration::from_millis(5)),
            _ => idle,
        }
    }

    /// Whether rows wait to be chained.
    pub(crate) fn chain_pending(&self) -> bool {
        self.head.chained().is_none()
    }

    /// Whether the daily compaction scheduled at `at` runs now: once its
    /// time has come and no row waits to be chained, since a compaction
    /// would first chain them all at once (#700).
    pub(crate) fn compaction_due(&self, at: Instant, now: Instant) -> bool {
        now >= at && !self.chain_pending()
    }

    /// Chain one batch of the rows that wait; whether any still waits.
    fn chain_step(&mut self) -> StoreResult<bool> {
        let chain::Head::Pending(backfill) = &mut self.head else {
            return Ok(false);
        };
        let stepped = chain::step(&self.connection, backfill);
        backfill.failed = stepped.is_err();
        if let Some(head) = stepped? {
            self.head = chain::Head::Chained(head);
        }
        Ok(self.chain_pending())
    }

    /// Chain every row that waits, now: before a compaction, whose gaps
    /// need the digests of the rows it deletes.
    fn chain_all(&mut self) -> StoreResult<retention::ChainedLog> {
        while self.chain_step()? {}
        Ok(retention::ChainedLog::new())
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
                match self.decide_admission(prepared, request_id, now_ms).outcome {
                    Outcome::Status {
                        mut state,
                        summary: Some(mut summary),
                    } => {
                        let deadline = Instant::now() + Duration::from_millis(50);
                        for id in state.workspaces().keys() {
                            summary.semantic_status.insert(
                                id.as_str().to_owned(),
                                if self.built_index(id.as_str(), deadline).is_some() {
                                    langspan_core::SemanticStatus::Warm
                                } else {
                                    langspan_core::SemanticStatus::Cold
                                },
                            );
                        }
                        shrink_status(&mut state, &mut summary, |state, summary| {
                            fits(&(state, summary), PAGE_BUDGET_BYTES)
                        });
                        Outcome::Status {
                            state,
                            summary: Some(summary),
                        }
                    }
                    Outcome::Dashboard { mut dashboard } => {
                        let mut denials = self.denials(now_ms)?;
                        let deferred = self.deferred_landings();
                        denials.deferred_landings = dashboard
                            .agents
                            .iter()
                            .filter_map(|agent| agent.session_id.as_ref())
                            .filter(|session| deferred.contains(*session))
                            .cloned()
                            .collect();
                        dashboard.denials = Some(denials);
                        dashboard.collisions = self.all_collisions(true)?;
                        Outcome::Dashboard { dashboard }
                    }
                    Outcome::Workspaces { workspaces, next } => workspace_page(workspaces, next),
                    Outcome::Trails {
                        workspace_id,
                        mut trails,
                        mut omitted,
                    } => {
                        while trails.len() > 1 && !fits(&trails, PAGE_BUDGET_BYTES) {
                            trails.pop();
                            omitted += 1;
                        }
                        Outcome::Trails {
                            workspace_id,
                            trails,
                            omitted,
                        }
                    }
                    Outcome::Recap { mut recap } => {
                        recap.since = self.since(prepared)?;
                        recap.collisions = self
                            .collision_list(&recap.workspace_id, true)?
                            .unwrap_or_default();
                        recap.attach_usage(&self.read_usage(Some(&recap.workspace_id), None)?);
                        recap.shrink_until(|recap| fits(recap, PAGE_BUDGET_BYTES));
                        Outcome::Recap { recap }
                    }
                    // Within the daemon's frame. The MCP result carries the
                    // answer twice, once escaped again as text, so the MCP
                    // adapter trims it once more against its encoded result.
                    Outcome::Recall { mut recall } => {
                        recall.shrink_until(|recall| fits(recall, HISTORY_BUDGET_BYTES));
                        Outcome::Recall { recall }
                    }
                    outcome => outcome,
                }
            }
            Route::Store => self.stored(original, prepared, request_id, now_ms)?,
            Route::Decide | Route::Index | Route::Internal => {
                let decision = self.decide_admission(prepared, request_id, now_ms);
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
                if self.semantic_blocking {
                    self.record_grant(prepared, &decision.outcome);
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
            let head: Option<i64> =
                self.connection
                    .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))?;
            let head_seq = head.map_or(0, |seq| u64::try_from(seq).unwrap_or(0));
            let paused = self.paused(now_ms)?;
            return self.daily(None, *from_ms, self.anchored_now_ms(), now_ms, |query| {
                let history = self.conflict_receipts(query.events)?;
                Ok(Outcome::StateSummary {
                    summary: langspan_core::state_summary_with_receipts(
                        &self.state,
                        root.as_deref(),
                        query,
                        &paused,
                        &history,
                    ),
                    head_seq,
                })
            });
        }
        Ok(match command {
            Command::StatusRecords { after, page_bytes } => {
                self.status_page(after.as_deref(), *page_bytes, |record| {
                    serde_json::to_string(record).map_err(|error| error.to_string())
                })
            }
            Command::Events { after, limit } => self.events(*after, *limit)?,
            Command::Compact { keep_days, apply } => self.compact(*keep_days, *apply)?,
            Command::Today {
                workspace_id,
                from_ms,
            } => self.today(
                workspace_id.as_deref(),
                *from_ms,
                self.anchored_now_ms(),
                now_ms,
            )?,
            Command::GitTrouble { workspace_id } => self.git_trouble(workspace_id)?,
            Command::Collisions {
                workspace_id,
                open_only,
            } => self.collisions(workspace_id, *open_only)?,
            Command::CollisionResolve {
                workspace_id,
                collision_id,
                session_id,
            } => self.collision_resolve(workspace_id, collision_id, session_id.as_deref())?,
            Command::Report {
                workspace_id,
                from_ms,
            } => self.report(workspace_id, *from_ms, self.anchored_now_ms())?,
            Command::Count { days } => self.count(days)?,
            Command::Usage {
                workspace_id,
                from_ms,
            } => self.usage(workspace_id.as_deref(), *from_ms)?,
            Command::History {
                workspace_id,
                name,
                path,
                limit,
                before_seq,
            } => self.history(
                (workspace_id, name, path.as_deref()),
                *limit,
                *before_seq,
                now_ms,
            )?,
            Command::RemoteSent {
                workspace_id,
                limit,
            } => self.sent(workspace_id, *limit)?,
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
        snapshot: Option<(&str, &str, &str)>,
    ) -> StoreResult<()> {
        self.commit_receipted(events, receipt, None, snapshot)
    }

    fn commit_receipted(
        &mut self,
        events: &[Event],
        receipt: Option<(&str, &Command, &Outcome)>,
        settlement: Option<replay::Settlement<'_>>,
        snapshot: Option<(&str, &str, &str)>,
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
        let mut head = self.head.chained().map(str::to_owned);
        for (event, json) in events.iter().zip(&encoded) {
            head = head.map(|head| chain::link(&head, json));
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
                transaction.execute(
                    "DELETE FROM git_snapshots WHERE workspace_id = ?1",
                    [workspace_id],
                )?;
            }
        }
        if let Some((request_id, command, outcome)) = receipt {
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
        if let Some((workspace_id, snapshot_json, summary_json)) = snapshot {
            self.rescans.remove(workspace_id);
            transaction.execute(
                "INSERT INTO git_snapshots(workspace_id,snapshot_json,summary_json) VALUES (?1,?2,?3)
                 ON CONFLICT(workspace_id) DO UPDATE SET snapshot_json=excluded.snapshot_json,summary_json=excluded.summary_json",
                params![workspace_id, snapshot_json, summary_json],
            )?;
        }
        transaction.commit()?;
        self.state = next_state;
        if self.semantic_blocking {
            self.semantic_claims.extend(events);
        }
        if let Some(head) = head {
            self.head = chain::Head::Chained(head);
        }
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
        if let Some(tap) = &mut self.tap {
            let room = TAP_LIMIT.saturating_sub(tap.events.len());
            let keep = tap.keep;
            tap.events.extend(
                events
                    .iter()
                    .filter(|event| keep(event))
                    .take(room)
                    .cloned(),
            );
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
        connection.execute_batch(NEWEST_WRITER)?;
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
                let name = store_file_name(path);
                format!(
                    "this store was last written by LangSpan {newer} and holds records this build ({}) cannot read; start LangSpan {newer} or later, or stop the daemon, move {} (and {name}-wal, {name}-shm if present) aside, and restart to start with an empty store (this discards coordination history)",
                    build_version,
                    path.display()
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
        faults.at(FaultPoint::BetweenWriters)?;
        connection.execute_batch(OLDEST_WRITER)?;
        let oldest: Option<String> = connection
            .query_row("SELECT version FROM oldest_writer", [], |row| row.get(0))
            .optional()?;
        match oldest {
            None => {
                connection.execute(
                    "INSERT INTO oldest_writer (id, version) VALUES (1, ?1)",
                    [OLDEST_WRITER_UNKNOWN],
                )?;
            }
            Some(existing) => {
                if let (Some(recorded), Some(this_ver)) = (release(&existing), this)
                    && this_ver < recorded
                {
                    connection.execute(
                        "UPDATE oldest_writer SET version = ?1 WHERE id = 1",
                        [build_version],
                    )?;
                }
            }
        }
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
    use langspan_core::HISTORY_EVENTS;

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

    /// Issue #700: while rows wait to be chained, the coordinator maintains
    /// the store again without waiting for a request, and holds the daily
    /// compaction back; once they are chained, both return to normal. A
    /// real file: the rows an earlier build left are set up on disk.
    #[test]
    fn the_owner_keeps_chaining_and_holds_compaction_while_rows_wait() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-chain-wait-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("state.sqlite");
        drop(Store::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE events SET digest = NULL", [])
            .unwrap();
        let idle = Duration::from_millis(100);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.maintenance_wait(idle), Duration::ZERO);
        assert!(!store.compaction_due(Instant::now(), Instant::now()));
        store.maintain(1).unwrap();
        assert_eq!(store.maintenance_wait(idle), Duration::ZERO);
        store.maintain(1).unwrap();
        assert_eq!(store.maintenance_wait(idle), idle);
        assert!(store.compaction_due(Instant::now(), Instant::now()));
        drop(store);
        assert!(chain::verify(&path).unwrap().ok);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// Issue #259, at the store: events the client does not read count
    /// against neither the page's bytes nor its limit, and those after the
    /// last event it reads are left to the next page.
    #[test]
    fn an_event_page_does_not_spend_its_budget_on_unread_events() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-event-page-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let mut commands: Vec<Command> = (0..30)
            .map(|n| Command::WorkspaceRegister {
                workspace_id: format!("w{n}"),
                root: format!("/{n}{}", "a".repeat(2000)),
            })
            .collect();
        let register = |session: &str| Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "w0".into(),
            parent: None,
            headless: false,
        };
        commands.extend([register("one"), register("two")]);
        commands.push(Command::WorkspaceRegister {
            workspace_id: "late".into(),
            root: "/late".into(),
        });
        for (index, command) in commands.iter().enumerate() {
            let execution = store
                .execute(&format!("fixture-{index}"), command, command, 1)
                .unwrap();
            assert!(!matches!(execution.outcome, Outcome::Error { .. }));
        }
        let sessions = |event: &Event| matches!(event, Event::SessionRegistered { .. });
        let page = |after, limit| match store.event_page(after, limit, sessions, false).unwrap() {
            Outcome::Events { events } => events,
            other => panic!("{other:?}"),
        };
        let first = page(0, 1);
        let last = first.last().unwrap();
        assert!(
            sessions(&last.event),
            "the page reached a session: {first:?}"
        );
        assert!(first.len() > 30, "the workspaces were held for the reply");
        let second = page(last.seq, 1);
        assert!(sessions(&second.last().unwrap().event));
        let rest = page(second.last().unwrap().seq, 1);
        assert_eq!(rest.len(), 1, "{rest:?}");
        assert!(!sessions(&rest[0].event));
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// `count` runs in the daemon's request handler too: reading refusals
    /// and a session's later admissions must use their partial indexes, not
    /// read the whole log.
    #[test]
    fn the_count_lookups_read_their_indexes() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-count-plan-{}-{}",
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
        let refusals = plan(REFUSAL_ROWS, &[&10i64]);
        let earlier = plan(REFUSAL_EARLIER, &[&10i64]);
        let grants = plan(GRANTS_AFTER, &[&"session", &1i64, &16i64]);
        let grant = plan(GRANT_OF_LEASE, &[&"session", &"lease"]);
        let sent = plan(SENT_MESSAGE, &[&"work", &"m-1"]);
        let retracted = plan(RETRACTED_AFTER, &[&1i64, &"work", &"m-1"]);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        for (steps, index) in [
            (&refusals, "events_write_refused"),
            (&earlier, "events_write_refused"),
            (&grants, "events_grant_session"),
            (&grant, "events_grant_session"),
            (&sent, "events_history"),
            (&retracted, "events_retracted"),
        ] {
            assert!(steps.iter().any(|step| step.contains(index)), "{steps:?}");
        }
    }

    /// `today` runs in the daemon's request handler: finding the anchor must
    /// read the generation markers only, not every older event of a long
    /// generation.
    #[test]
    fn the_anchor_lookup_reads_only_generation_markers() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-anchor-plan-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let store = Store::open(&directory.join("state.sqlite")).unwrap();
        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {ANCHOR_LOOKUP}"))
            .unwrap()
            .query_map([1_000_000i64], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("events_generation_marker")),
            "{plan:?}"
        );
    }

    const ANCHOR_AHEAD_OF_WALL_CLOCK_MS: u64 = 60 * 60 * 1000;

    fn open_with_anchor_ahead_of_wall_clock(path: &Path) -> Store {
        Store::open_with_wall_clock(
            path,
            Box::new(|| wall_now_ms() + ANCHOR_AHEAD_OF_WALL_CLOCK_MS),
        )
        .unwrap()
    }

    fn anchored_now_ms(store: &Store) -> u64 {
        let anchor = store.state.clock_anchor().unwrap();
        anchor.wall(crate::time::clock::now_ms())
    }

    #[test]
    fn a_since_start_after_the_anchor_but_before_the_wall_clock_is_not_refused() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-window-start-behind-wall-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open_with_wall_clock(
            &directory.join("state.sqlite"),
            Box::new(|| wall_now_ms() - ANCHOR_AHEAD_OF_WALL_CLOCK_MS),
        )
        .unwrap();
        let mut run = |id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            store.execute(id, &command, &command, now).unwrap().outcome
        };
        run(
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
        );
        let thirty_seconds_ago_on_the_wall_clock = wall_now_ms() - 30_000;
        let outcomes = [
            run(
                "today",
                Command::Today {
                    workspace_id: Some("work".into()),
                    from_ms: thirty_seconds_ago_on_the_wall_clock,
                },
            ),
            run(
                "report",
                Command::Report {
                    workspace_id: "work".into(),
                    from_ms: thirty_seconds_ago_on_the_wall_clock,
                },
            ),
            run(
                "usage",
                Command::Usage {
                    workspace_id: Some("work".into()),
                    from_ms: Some(thirty_seconds_ago_on_the_wall_clock),
                },
            ),
        ];
        drop(run);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        for outcome in outcomes {
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
    }

    #[test]
    fn a_recap_away_gap_counts_from_the_anchored_now() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-recap-away-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open_with_wall_clock(
            &directory.join("state.sqlite"),
            Box::new(|| wall_now_ms() - ANCHOR_AHEAD_OF_WALL_CLOCK_MS),
        )
        .unwrap();
        let at_ms = crate::time::clock::now_ms().saturating_sub(1_000);
        let alice = "claude-code.alice";
        for (id, command) in [
            (
                "w",
                Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root: "/repos/work".into(),
                },
            ),
            (
                "s",
                Command::SessionRegister {
                    session_id: alice.into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            ),
            (
                "p",
                Command::SessionPrompt {
                    session_id: alice.into(),
                    summary: "carry on".into(),
                    line_digests: Vec::new(),
                },
            ),
        ] {
            let outcome = store
                .execute(id, &command, &command, at_ms)
                .unwrap()
                .outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
        let recap = Command::Recap {
            workspace_id: "work".into(),
            tag: None,
            since: Some(langspan_core::SinceFrom::Away { after_ms: 1 }),
        };
        let prompted_ms = store.state.clock_anchor().unwrap().wall(at_ms);
        let min_gap = anchored_now_ms(&store) - prompted_ms;
        let away_ms = store.since(&recap).unwrap().unwrap().away_ms.unwrap();
        let max_gap = anchored_now_ms(&store) - prompted_ms;
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(
            (min_gap..=max_gap).contains(&away_ms),
            "away gap {away_ms} ms outside anchored range {min_gap}..={max_gap} ms"
        );
    }

    #[test]
    fn report_and_today_until_now_include_an_event_placed_after_a_stall_at_open() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-report-until-now-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = open_with_anchor_ahead_of_wall_clock(&directory.join("state.sqlite"));
        let run = |store: &mut Store, id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            let outcome = store.execute(id, &command, &command, now).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            outcome
        };
        let alice = "claude-code.alice";
        run(
            &mut store,
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
        );
        run(
            &mut store,
            "s",
            Command::SessionRegister {
                session_id: alice.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
        run(
            &mut store,
            "p",
            Command::SessionPrompt {
                session_id: alice.into(),
                summary: "carry on".into(),
                line_digests: Vec::new(),
            },
        );
        run(
            &mut store,
            "read",
            Command::ObserveSource {
                session_id: alice.into(),
                files: vec![langspan_core::ObservedFile {
                    path: "src/lib.rs".into(),
                    state: langspan_core::FileState::Missing,
                }],
                origin: langspan_core::SourceOrigin::Read,
            },
        );
        let report = run(
            &mut store,
            "report",
            Command::Report {
                workspace_id: "work".into(),
                from_ms: 0,
            },
        );
        let today = run(
            &mut store,
            "today",
            Command::Today {
                workspace_id: Some("work".into()),
                from_ms: 0,
            },
        );
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        let Outcome::Report { report } = report else {
            panic!("{report:?}");
        };
        let reads = report
            .sessions
            .iter()
            .find(|row| row.session_id == alice)
            .map(|row| row.counts.reads_reported);
        assert_eq!(reads, Some(1), "{report:#?}");
        let Outcome::Today { today } = today else {
            panic!("{today:?}");
        };
        let prompts = today
            .sessions
            .iter()
            .find(|row| row.session_id == alice)
            .map(|row| row.prompts);
        assert_eq!(prompts, Some(1), "{today:#?}");
    }

    #[test]
    fn a_removed_workspace_keeps_no_member_when_no_registration_follows() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-report-removed-member-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = open_with_anchor_ahead_of_wall_clock(&directory.join("state.sqlite"));
        let run = |store: &mut Store, id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            let outcome = store.execute(id, &command, &command, now).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        };
        let (alice, bob) = ("claude-code.alice", "claude-code.bob");
        let workspace = |workspace_id: &str| Command::WorkspaceRegister {
            workspace_id: workspace_id.into(),
            root: format!("/repos/{workspace_id}"),
        };
        let register = |session: &str| Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        };
        run(&mut store, "w-work", workspace("work"));
        run(&mut store, "w-elsewhere", workspace("elsewhere"));
        run(&mut store, "s-alice", register(alice));
        run(
            &mut store,
            "r",
            Command::WorkspaceRemove {
                workspace_id: "work".into(),
                apply: true,
            },
        );
        run(&mut store, "w-work-again", workspace("work"));
        run(&mut store, "s-bob", register(bob));
        let window_after_registrations_ms = anchored_now_ms(&store) + 1;
        let usage_a_second_later_ms = crate::time::clock::now_ms() + 1000;
        let generation = store.state.generation();
        let usage = |session: &str| Event::UsageRecorded {
            session_id: session.into(),
            workspace_id: "elsewhere".into(),
            model: None,
            tokens: langspan_core::TokenCounts {
                input: 1,
                output: 1,
                cache_write: 0,
                cache_read: 0,
            },
            at_ms: usage_a_second_later_ms,
            generation,
        };
        store.commit(&[usage(alice), usage(bob)], None).unwrap();
        let usage_wall_ms = store
            .state
            .clock_anchor()
            .unwrap()
            .wall(usage_a_second_later_ms);
        let outcome = store
            .report("work", window_after_registrations_ms, usage_wall_ms)
            .unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        let Outcome::Report { report } = outcome else {
            panic!("{outcome:?}");
        };
        let listed: Vec<&str> = report
            .sessions
            .iter()
            .map(|row| row.session_id.as_str())
            .collect();
        assert_eq!(listed, [bob], "{report:#?}");
    }

    /// Review 4704154106: Alice registers in `work` before the newest
    /// events the report reads; among them she reads a file, `work` is
    /// removed and she registers the same session in `elsewhere`. The read
    /// counts for `work` (registered again), the workspace she was in then,
    /// and not for `elsewhere`. Real SQLite: her first registration is only in the
    /// older part of the log.
    #[test]
    fn a_session_registered_again_elsewhere_keeps_its_earlier_read_in_its_old_workspace() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-report-members-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = open_with_anchor_ahead_of_wall_clock(&directory.join("state.sqlite"));
        store.today_events = 8;
        let run = |store: &mut Store, id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            let outcome = store.execute(id, &command, &command, now).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        };
        let alice = "claude-code.alice";
        for workspace in ["work", "elsewhere"] {
            run(
                &mut store,
                &format!("w-{workspace}"),
                Command::WorkspaceRegister {
                    workspace_id: workspace.into(),
                    root: format!("/repos/{workspace}"),
                },
            );
        }
        let register = |session: &str, workspace: &str| Command::SessionRegister {
            session_id: session.into(),
            workspace_id: workspace.into(),
            parent: None,
            headless: false,
        };
        run(&mut store, "s-alice", register(alice, "work"));
        run(
            &mut store,
            "s-filler",
            register("claude-code.filler", "elsewhere"),
        );
        let from_ms = anchored_now_ms(&store);
        let generation = store.state.generation();
        let filler: Vec<Event> = (0..store.today_events)
            .map(|_| Event::SessionSeen {
                session_id: "claude-code.filler".into(),
                at_ms: crate::time::clock::now_ms(),
                generation,
            })
            .collect();
        store.commit(&filler, None).unwrap();
        run(
            &mut store,
            "p",
            Command::SessionPrompt {
                session_id: alice.into(),
                summary: "carry on".into(),
                line_digests: Vec::new(),
            },
        );
        run(
            &mut store,
            "read",
            Command::ObserveSource {
                session_id: alice.into(),
                files: vec![langspan_core::ObservedFile {
                    path: "src/lib.rs".into(),
                    state: langspan_core::FileState::Missing,
                }],
                origin: langspan_core::SourceOrigin::Read,
            },
        );
        run(
            &mut store,
            "r",
            Command::WorkspaceRemove {
                workspace_id: "work".into(),
                apply: true,
            },
        );
        run(&mut store, "s-again", register(alice, "elsewhere"));
        run(
            &mut store,
            "w-work-again",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
        );
        let to_ms = anchored_now_ms(&store);
        let reads = |store: &Store, workspace: &str| {
            let outcome = store.report(workspace, from_ms, to_ms).unwrap();
            let Outcome::Report { report } = outcome else {
                panic!("{outcome:?}");
            };
            assert!(report.truncated, "{report:#?}");
            report
                .sessions
                .iter()
                .find(|row| row.session_id == alice)
                .map(|row| row.counts.reads_reported)
        };
        let (work, elsewhere) = (reads(&store, "work"), reads(&store, "elsewhere"));
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(work, Some(1));
        assert_eq!(elsewhere, Some(0));
    }

    /// Review 4703461855: an intent set before the newest `TODAY_EVENTS`
    /// events, whose session ends inside the window, is counted as left
    /// open. Real SQLite: the intent is only in the older part of the log.
    #[test]
    fn an_intent_set_before_the_events_read_is_left_open_when_its_session_ends() {
        assert_eq!(intents_left_open_after_older_log(false), 1);
    }

    /// Review 4703929181: removing the workspace ends the intent with it, so
    /// the session registered again under the same ID and ended without a
    /// new intent left none open, though the removal is in the older log.
    #[test]
    fn a_workspace_removed_before_the_events_read_ends_its_intents() {
        assert_eq!(intents_left_open_after_older_log(true), 0);
    }

    /// Alice sets an intent, then (when `remove`) the workspace is removed
    /// and registered again with her session, all before the newest
    /// `TODAY_EVENTS` events; she ends her session inside the window. Her
    /// `intents_left_open`.
    fn intents_left_open_after_older_log(remove: bool) -> u32 {
        let directory = std::env::temp_dir().join(format!(
            "langspan-report-intent-{remove}-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = open_with_anchor_ahead_of_wall_clock(&directory.join("state.sqlite"));
        let run = |store: &mut Store, id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            store.execute(id, &command, &command, now).unwrap();
        };
        run(
            &mut store,
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
        );
        for session in ["claude-code.alice", "claude-code.filler"] {
            run(
                &mut store,
                &format!("s-{session}"),
                Command::SessionRegister {
                    session_id: session.into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            );
        }
        run(
            &mut store,
            "i",
            Command::IntentSet {
                ttl_ms: None,
                session_id: "claude-code.alice".into(),
                paths: vec!["src/lib.rs".into()],
                summary: "rework the parser".into(),
            },
        );
        if remove {
            run(
                &mut store,
                "r",
                Command::WorkspaceRemove {
                    workspace_id: "work".into(),
                    apply: true,
                },
            );
            run(
                &mut store,
                "w2",
                Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root: "/repos/work".into(),
                },
            );
            for session in ["claude-code.alice", "claude-code.filler"] {
                run(
                    &mut store,
                    &format!("s2-{session}"),
                    Command::SessionRegister {
                        session_id: session.into(),
                        workspace_id: "work".into(),
                        parent: None,
                        headless: false,
                    },
                );
            }
        }
        let from_ms = anchored_now_ms(&store);
        let generation = store.state.generation();
        let filler: Vec<Event> = (0..TODAY_EVENTS)
            .map(|_| Event::SessionSeen {
                session_id: "claude-code.filler".into(),
                at_ms: crate::time::clock::now_ms(),
                generation,
            })
            .collect();
        store.commit(&filler, None).unwrap();
        run(
            &mut store,
            "p",
            Command::SessionPrompt {
                session_id: "claude-code.alice".into(),
                summary: "carry on".into(),
                line_digests: Vec::new(),
            },
        );
        run(
            &mut store,
            "e",
            Command::SessionEnd {
                session_id: "claude-code.alice".into(),
                trail: None,
            },
        );
        let outcome = store
            .report("work", from_ms, anchored_now_ms(&store))
            .unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        let Outcome::Report { report } = outcome else {
            panic!("{outcome:?}");
        };
        let alice = report
            .sessions
            .iter()
            .find(|row| row.session_id == "claude-code.alice")
            .unwrap_or_else(|| panic!("{report:#?}"));
        assert_eq!(alice.counts.intents_set, 0, "{report:#?}");
        alice.counts.intents_left_open
    }

    /// Review 4705125393: with no compaction snapshot, a report folds at
    /// most the newest `REPORT_HISTORY_EVENTS` intent and registration
    /// events before those it reads, however long the log, and says
    /// `partial` when an event it counts needed an older one. Real SQLite
    /// with more intent events than the window and the budget together:
    /// Alice registered before all of them and prompts inside the window.
    /// Reading every older event would find her workspace and count her;
    /// the bounded fold cannot, and says so.
    #[test]
    fn a_report_on_a_long_history_folds_at_most_the_budget_and_says_partial() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-report-budget-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        assert_eq!(
            (store.today_events, store.report_history_events),
            (TODAY_EVENTS, langspan_core::REPORT_HISTORY_EVENTS)
        );
        store.today_events = 4;
        store.report_history_events = 4;
        let run = |store: &mut Store, id: &str, command: Command| {
            let now = crate::time::clock::now_ms();
            store.execute(id, &command, &command, now).unwrap();
        };
        run(
            &mut store,
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
        );
        for session in ["claude-code.alice", "claude-code.filler"] {
            run(
                &mut store,
                &format!("s-{session}"),
                Command::SessionRegister {
                    session_id: session.into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            );
        }
        let generation = store.state.generation();
        let history: Vec<Event> = (0..8)
            .map(|index| {
                if index % 2 == 0 {
                    Event::IntentSet {
                        intent: langspan_core::Intent {
                            expires_at_ms: None,
                            session_id: "claude-code.filler".into(),
                            workspace_id: "work".into(),
                            paths: vec!["src/lib.rs".into()],
                            summary: "filler".into(),
                            generation,
                            changes: Vec::new(),
                            reads: Vec::new(),
                            parts: Vec::new(),
                        },
                    }
                } else {
                    Event::IntentEnded {
                        session_id: "claude-code.filler".into(),
                    }
                }
            })
            .collect();
        store.commit(&history, None).unwrap();
        let anchor = store.state.clock_anchor().unwrap();
        let from_ms = anchor.wall_ms + (crate::time::clock::now_ms() - anchor.clock_ms);
        run(
            &mut store,
            "p",
            Command::SessionPrompt {
                session_id: "claude-code.alice".into(),
                summary: "carry on".into(),
                line_digests: Vec::new(),
            },
        );
        let outcome = store.report("work", from_ms, from_ms + 60_000).unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        let Outcome::Report { report } = outcome else {
            panic!("{outcome:?}");
        };
        let report = serde_json::to_value(&report).unwrap();
        assert_eq!(report["partial"], serde_json::json!(true), "{report:#}");
        let rows = report["sessions"].as_array().unwrap();
        assert!(
            rows.iter()
                .all(|row| row["session_id"] != "claude-code.alice"),
            "{report:#}"
        );
    }

    /// The intent lookup reads only intent events, not the rest of the log.
    #[test]
    fn the_intent_lookup_reads_only_intent_events() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-intent-plan-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let store = Store::open(&directory.join("state.sqlite")).unwrap();
        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {INTENT_EVENTS_BEFORE}"))
            .unwrap()
            .query_map([0i64, 1_000_000i64, 10i64], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(
            plan.iter().any(|step| step.contains("events_report_state")),
            "{plan:?}"
        );
    }

    /// A definition's history (roadmap D4) also runs in the request handler:
    /// its reads go through the partial index of the five kinds it uses,
    /// and the anchors through the generation markers.
    #[test]
    fn history_reads_only_the_events_it_uses() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-history-plan-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let store = Store::open(&directory.join("state.sqlite")).unwrap();
        let plan = |sql: &str, arguments: &[i64]| -> Vec<String> {
            store
                .connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(rusqlite::params_from_iter(arguments), |row| {
                    row.get::<_, String>(3)
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let plans = [
            (plan(HISTORY_BEFORE, &[1_000_000, 10]), "events_history"),
            (plan(HISTORY_FOLLOWING, &[1, 10]), "events_history"),
            (plan(ANCHORS, &[]), "events_generation_marker"),
            (plan(MOVES_LOOKUP, &[10]), "events_moves"),
        ];
        let forgetting: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {FORGETTING_LOOKUP}"))
            .unwrap()
            .query_map(["note-1"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let retraction: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {RETRACTION_LOOKUP}"))
            .unwrap()
            .query_map(["message-1"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plans = plans.into_iter().chain([
            (forgetting, "events_forgotten"),
            (retraction, "events_retracted"),
        ]);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        for (steps, index) in plans {
            assert!(
                steps.iter().any(|step| step.contains(index)),
                "{index}: {steps:?}"
            );
        }
    }

    /// A forgotten note's text never comes back in a history, even when
    /// paging into old changes puts its forgetting behind more following
    /// events than one answer reads.
    #[test]
    fn paging_into_old_history_never_shows_a_forgotten_note() {
        use langspan_core::{InterfaceChange, InterfaceNotice, Message, Note, Recipient, Stamp};
        let directory = std::env::temp_dir().join(format!(
            "langspan-history-forgotten-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let register = Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: directory.to_string_lossy().into_owned(),
        };
        store.execute("w", &register, &register, 0).unwrap();
        let at = Stamp {
            at_ms: 1_000,
            generation: store.state.generation(),
        };
        let text = "the retry loop deadlocks under load";
        let kept = "retries are capped at three";
        let remembered = |note_id: &str, text: &str| Event::Remembered {
            note: Note {
                note_id: note_id.into(),
                workspace_id: "work".into(),
                author: None,
                text: text.into(),
                paths: vec!["src/save.rs".into()],
                anchor: None,
                anchor_state: None,
                tags: Vec::new(),
            },
            at: Some(at),
        };
        store
            .commit(
                &[
                    remembered("note-1", text),
                    remembered("note-2", kept),
                    Event::InterfaceChanged {
                        notice: InterfaceNotice {
                            notice_id: "n-1".into(),
                            workspace_id: "work".into(),
                            path: "src/save.rs".into(),
                            changes: vec![InterfaceChange {
                                name: "save".into(),
                                kind: "function".into(),
                                change: "signature_changed".into(),
                                before: Some("fn save()".into()),
                                after: Some("fn save(retries: u32)".into()),
                                before_arity: None,
                                after_arity: None,
                                before_count: None,
                                after_count: None,
                                after_name: None,
                                before_name: None,
                                evidence: None,
                                before_path: None,
                                private: false,
                            }],
                            dependents: Vec::new(),
                            elsewhere: Vec::new(),
                            by_session: None,
                            at_ms: at.at_ms,
                            generation: at.generation,
                        },
                    },
                ],
                None,
            )
            .unwrap();
        let changed: i64 = store
            .connection
            .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))
            .unwrap();
        let messages: Vec<Event> = (0..HISTORY_EVENTS)
            .map(|index| Event::MessageSent {
                message: Message {
                    message_id: format!("m-{index}"),
                    workspace_id: "work".into(),
                    from: None,
                    to: Recipient::Everyone {},
                    text: "unrelated".into(),
                    paths: Vec::new(),
                    acknowledged: Vec::new(),
                    retracted: false,
                    remote: false,
                    sender_source: None,
                },
                at_ms: Some(at.at_ms),
                generation: Some(at.generation),
            })
            .collect();
        store.commit(&messages, None).unwrap();
        store
            .commit(
                &[Event::Forgotten {
                    workspace_id: "work".into(),
                    note_id: "note-1".into(),
                }],
                None,
            )
            .unwrap();

        let before = u64::try_from(changed).unwrap() + 1;
        let outcome = store
            .history(("work", "save", None), 10, Some(before), at.at_ms)
            .unwrap();
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        let Outcome::History { history } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(history.entries.len(), 1, "{history:?}");
        let notes: Vec<&str> = history.entries[0]
            .notes
            .iter()
            .map(|note| note.note_id.as_str())
            .collect();
        assert_eq!(notes, ["note-2"], "{history:?}");
        assert!(
            !serde_json::to_string(&history).unwrap().contains(text),
            "{history:?}"
        );
    }

    /// Roadmap D7: the next page of a moved file's history, asked by its new
    /// path from before the move, still includes what was recorded under
    /// the old path: the move is read whatever the page's cursor.
    #[test]
    fn the_next_page_of_a_moved_files_history_keeps_its_old_path() {
        use langspan_core::{InterfaceChange, InterfaceNotice};
        let directory = std::env::temp_dir().join(format!(
            "langspan-history-moved-page-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let register = Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: directory.to_string_lossy().into_owned(),
        };
        store.execute("w", &register, &register, 0).unwrap();
        let generation = store.state.generation();
        let notice = |id: &str, path: &str, change: InterfaceChange| Event::InterfaceChanged {
            notice: InterfaceNotice {
                notice_id: id.into(),
                workspace_id: "work".into(),
                path: path.into(),
                changes: vec![change],
                dependents: Vec::new(),
                elsewhere: Vec::new(),
                by_session: None,
                at_ms: 1_000,
                generation,
            },
        };
        let changed = |after: &str| InterfaceChange {
            name: "save".into(),
            kind: "function".into(),
            change: "signature_changed".into(),
            before: Some("fn save()".into()),
            after: Some(after.into()),
            before_arity: None,
            after_arity: None,
            before_count: None,
            after_count: None,
            after_name: None,
            before_name: None,
            evidence: None,
            before_path: None,
            private: false,
        };
        let moved = InterfaceChange {
            change: "renamed".into(),
            before: Some("fn save(b: u32)".into()),
            after_name: Some("save".into()),
            before_name: Some("save".into()),
            evidence: Some("file_moved".into()),
            before_path: Some("src/a.rs".into()),
            ..changed("fn save(b: u32)")
        };
        store
            .commit(
                &[
                    notice("n-1", "src/a.rs", changed("fn save(a: u32)")),
                    notice("n-2", "src/a.rs", changed("fn save(b: u32)")),
                    notice("n-3", "src/b.rs", moved),
                ],
                None,
            )
            .unwrap();
        let page = |before_seq| match store
            .history(("work", "save", Some("src/b.rs")), 1, before_seq, 1_000)
            .unwrap()
        {
            Outcome::History { history } => history,
            outcome => panic!("{outcome:?}"),
        };
        let mut seen = Vec::new();
        let mut before_seq = None;
        loop {
            let history = page(before_seq);
            seen.extend(history.entries.iter().map(|entry| entry.notice_id.clone()));
            match history.next_seq {
                Some(next) if seen.len() < 10 => before_seq = Some(next),
                _ => break,
            }
        }
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(seen, ["n-3", "n-2", "n-1"]);
    }

    /// A withdrawn message's text never comes back in a history, whether
    /// its withdrawal is within the events one answer reads or behind more
    /// following events than that.
    #[test]
    fn history_never_shows_a_withdrawn_message() {
        use langspan_core::{InterfaceChange, InterfaceNotice, Message, Recipient, Stamp};
        for filler in [0, HISTORY_EVENTS] {
            let directory = std::env::temp_dir().join(format!(
                "langspan-history-retracted-{}-{}-{filler}",
                std::process::id(),
                wall_now_ms()
            ));
            std::fs::create_dir(&directory).unwrap();
            let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
            let register = Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: directory.to_string_lossy().into_owned(),
            };
            store.execute("w", &register, &register, 0).unwrap();
            let at = Stamp {
                at_ms: 1_000,
                generation: store.state.generation(),
            };
            let withdrawn = "save now takes the retry count";
            let kept = "callers of save pass three";
            let sent = |message_id: &str, text: &str, paths: Vec<String>| Event::MessageSent {
                message: Message {
                    message_id: message_id.into(),
                    workspace_id: "work".into(),
                    from: None,
                    to: Recipient::Everyone {},
                    text: text.into(),
                    paths,
                    acknowledged: Vec::new(),
                    retracted: false,
                    remote: false,
                    sender_source: None,
                },
                at_ms: Some(at.at_ms),
                generation: Some(at.generation),
            };
            store
                .commit(
                    &[
                        sent("m-withdrawn", withdrawn, vec!["src/save.rs".into()]),
                        sent("m-kept", kept, vec!["src/save.rs".into()]),
                        Event::InterfaceChanged {
                            notice: InterfaceNotice {
                                notice_id: "n-1".into(),
                                workspace_id: "work".into(),
                                path: "src/save.rs".into(),
                                changes: vec![InterfaceChange {
                                    name: "save".into(),
                                    kind: "function".into(),
                                    change: "signature_changed".into(),
                                    before: Some("fn save()".into()),
                                    after: Some("fn save(retries: u32)".into()),
                                    before_arity: None,
                                    after_arity: None,
                                    before_count: None,
                                    after_count: None,
                                    after_name: None,
                                    before_name: None,
                                    evidence: None,
                                    before_path: None,
                                    private: false,
                                }],
                                dependents: Vec::new(),
                                elsewhere: Vec::new(),
                                by_session: None,
                                at_ms: at.at_ms,
                                generation: at.generation,
                            },
                        },
                    ],
                    None,
                )
                .unwrap();
            let changed: i64 = store
                .connection
                .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))
                .unwrap();
            let unrelated: Vec<Event> = (0..filler)
                .map(|index| sent(&format!("m-{index}"), "unrelated", Vec::new()))
                .collect();
            if !unrelated.is_empty() {
                store.commit(&unrelated, None).unwrap();
            }
            store
                .commit(
                    &[Event::MessageRetracted {
                        workspace_id: "work".into(),
                        message_id: "m-withdrawn".into(),
                        by: None,
                    }],
                    None,
                )
                .unwrap();

            let before = u64::try_from(changed).unwrap() + 1;
            let paged = store
                .history(("work", "save", None), 10, Some(before), at.at_ms)
                .unwrap();
            let newest = (filler == 0).then(|| {
                store
                    .history(("work", "save", None), 10, None, at.at_ms)
                    .unwrap()
            });
            drop(store);
            std::fs::remove_dir_all(&directory).unwrap();
            for outcome in std::iter::once(paged).chain(newest) {
                let Outcome::History { history } = outcome else {
                    panic!("{outcome:?}");
                };
                assert_eq!(history.entries.len(), 1, "{filler}: {history:?}");
                let messages: Vec<&str> = history.entries[0]
                    .messages
                    .iter()
                    .map(|message| message.message_id.as_str())
                    .collect();
                assert_eq!(messages, ["m-kept"], "{filler}: {history:?}");
                assert!(
                    !serde_json::to_string(&history).unwrap().contains(withdrawn),
                    "{filler}: {history:?}"
                );
            }
        }
    }

    #[test]
    fn fresh_schema_creation_records_both_writers_in_the_same_transaction() {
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
            let oldest: Option<String> = conn
                .query_row("SELECT version FROM oldest_writer", [], |row| row.get(0))
                .optional()
                .unwrap();
            assert_eq!(newest.as_deref(), Some(env!("CARGO_PKG_VERSION")));
            assert_eq!(oldest.as_deref(), Some(env!("CARGO_PKG_VERSION")));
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
            conn.execute_batch(
                "CREATE TABLE oldest_writer (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    version TEXT NOT NULL
                 );
                 CREATE TRIGGER fail_oldest BEFORE INSERT ON oldest_writer
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated crash');
                 END;",
            )
            .unwrap();
            let err = create_fresh_schema(&mut conn, env!("CARGO_PKG_VERSION"))
                .expect_err("create_fresh_schema must fail when oldest_writer insert aborts");
            assert!(err.to_string().contains("simulated crash"), "{err}");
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
            let newest_exists = conn
                .query_row(
                    "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'newest_writer'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .unwrap()
                .is_some();
            assert!(!newest_exists, "newest_writer table must roll back");
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn an_at_next_build_reopens_the_store_it_created() {
        for build_version in [
            "0.56.1-next.20261210153000.ab12cd3",
            "0.56.1-next.20261210153000.g1234567",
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
            assert_eq!(release(build_version), Some([0, 56, 1]));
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

    #[test]
    fn a_retry_past_the_event_window_is_not_a_new_conflict() {
        let directory = std::env::temp_dir().join(format!(
            "langspan-conflict-window-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let later = crate::time::clock::now_ms();
        let earlier = later.saturating_sub(10_000);
        let run = |store: &mut Store, id: &str, command: Command, now: u64| {
            let outcome = store
                .execute(id, &command, &command, now)
                .unwrap_or_else(|error| panic!("{id}: {error}"))
                .outcome;
            assert!(
                !matches!(outcome, Outcome::Error { .. }),
                "{id}: {outcome:?}"
            );
            outcome
        };
        let admit = |session: &str| Command::Admit {
            session_id: session.into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 60_000,
        };
        let register = |session: &str| Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        };
        run(
            &mut store,
            "workspace",
            Command::WorkspaceRegister {
                workspace_id: "app".into(),
                root: "/repos/app".into(),
            },
            earlier,
        );
        run(&mut store, "bob", register("bob"), earlier);
        run(&mut store, "alice", register("alice"), earlier);
        run(&mut store, "grant", admit("bob"), earlier);
        assert!(matches!(
            run(&mut store, "denied", admit("alice"), earlier),
            Outcome::Conflict { .. }
        ));
        assert_eq!(store.state().leases()["grant"].status, LeaseStatus::Active);
        let opened: i64 = store
            .connection
            .query_row("SELECT coalesce(max(seq), 0) FROM events", [], |row| {
                row.get(0)
            })
            .unwrap();
        let generation = store.state.generation();
        store
            .commit(
                &(0..4)
                    .map(|_| Event::SessionSeen {
                        session_id: "bob".into(),
                        at_ms: later,
                        generation,
                    })
                    .collect::<Vec<_>>(),
                None,
            )
            .unwrap();
        assert!(matches!(
            run(&mut store, "denied-again", admit("alice"), later),
            Outcome::Conflict { .. }
        ));
        let after_retry: i64 = store
            .connection
            .query_row("SELECT coalesce(max(seq), 0) FROM events", [], |row| {
                row.get(0)
            })
            .unwrap();
        store.today_events = usize::try_from(after_retry - opened).unwrap();
        let anchor = store.state.clock_anchor().unwrap();
        let from_ms = anchor.wall(earlier) + 1;
        let conflicts = |store: &mut Store, id: &str| match run(
            store,
            id,
            Command::StateSummary {
                root: None,
                from_ms,
            },
            later,
        ) {
            Outcome::StateSummary { summary, .. } => summary.collisions_avoided_today,
            other => panic!("{other:?}"),
        };
        assert_eq!(conflicts(&mut store, "summary-retry"), 0);
        run(
            &mut store,
            "complete",
            Command::Complete {
                session_id: "bob".into(),
                lease_id: "grant".into(),
            },
            later,
        );
        run(&mut store, "grant-again", admit("bob"), later);
        assert!(matches!(
            run(&mut store, "denied-new", admit("alice"), later),
            Outcome::Conflict { .. }
        ));
        let after_new: i64 = store
            .connection
            .query_row("SELECT coalesce(max(seq), 0) FROM events", [], |row| {
                row.get(0)
            })
            .unwrap();
        store.today_events = usize::try_from(after_new - after_retry).unwrap();
        assert_eq!(conflicts(&mut store, "summary-new"), 1);
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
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
            trail: None,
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

    #[test]
    fn the_events_no_account_reads_change_no_account() {
        let directory =
            std::env::temp_dir().join(format!("langspan-unread-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite")).unwrap();
        let scanned = |omitted| Command::ObserveScan {
            workspace_id: "work".into(),
            failure: None,
            coverage: Some(langspan_core::ScanCoverage {
                omitted,
                ..Default::default()
            }),
        };
        let commands = [
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
            scanned(1),
            Command::SessionRegister {
                session_id: "claude-code.a".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
            scanned(2),
            Command::ObserveSessionLiveness {
                session_id: "claude-code.a".into(),
                process: langspan_core::ProcessIdentity {
                    pid: 7,
                    start_token: "1".into(),
                },
                status: langspan_core::LivenessStatus::Alive,
            },
        ];
        for (id, command) in commands.iter().enumerate() {
            let outcome = store.execute(&id.to_string(), command, command, 1);
            let outcome = outcome.unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
        let (events, anchor, earlier) = Store::newest_events(&store.connection, 100).unwrap();
        let stored: Vec<langspan_core::RecordedEvent> = store
            .connection
            .prepare("SELECT seq, event_json FROM events ORDER BY seq")
            .unwrap()
            .query_map([], |row| {
                Ok(langspan_core::RecordedEvent {
                    seq: row.get::<_, i64>(0)?.unsigned_abs(),
                    event: serde_json::from_str(&row.get::<_, String>(1)?).unwrap(),
                })
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let unread = |event: &langspan_core::RecordedEvent| {
            matches!(
                event.event,
                Event::ScanCoverageObserved { .. } | Event::SessionLivenessObserved { .. }
            )
        };
        assert_eq!(stored.iter().filter(|event| unread(event)).count(), 3);
        assert_ne!(events, stored);
        let window = langspan_core::TodayWindow {
            from_ms: 0,
            to_ms: wall_now_ms(),
        };
        let accounts = |events: &[langspan_core::RecordedEvent]| {
            let query = langspan_core::TodayQuery {
                workspace_id: Some("work"),
                window,
                events,
                anchor,
                earlier,
                retained_from_ms: None,
                now_ms: 2,
            };
            let since = langspan_core::SinceQuery {
                workspace_id: "work",
                from: langspan_core::SinceFrom::Seq { seq: 1 },
                events,
                anchor,
                earlier,
                retained_from_ms: None,
                wall_now_ms: window.to_ms,
            };
            serde_json::to_string(&(
                langspan_core::today(&store.state, &query),
                langspan_core::since(&store.state, &since),
            ))
            .unwrap()
        };
        assert_eq!(accounts(&events), accounts(&stored));
        drop(store);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
