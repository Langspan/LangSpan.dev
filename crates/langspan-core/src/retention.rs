//! What removing old records from the event log accepts and reports.

use serde::{Deserialize, Serialize};

/// The retention windows a compaction accepts, in days, inclusive. The lower bound
/// stays well above any client's retry time, since a retry whose receipt
/// was removed is a new request.
pub const MIN_RETENTION_DAYS: u32 = 7;
pub const MAX_RETENTION_DAYS: u32 = 3650;

/// One compaction of the event log (ADR 0025, J7). Times are wall-clock
/// Unix milliseconds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompactionReport {
    /// False for a dry run, which deleted nothing.
    pub applied: bool,
    pub keep_days: u32,
    /// Records written before this time are older than the window.
    pub cutoff_ms: u64,
    /// The sequence the derived state is snapshotted at: events at or below
    /// it are no longer replayed at start. `None` when none is kept.
    pub snapshot_seq: Option<u64>,
    /// Events removed (or to be removed), and their sequence range.
    pub events: u64,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub receipts: u64,
    /// Bytes of the removed records. SQLite reuses the space for new records
    /// rather than shrinking the file.
    pub bytes: u64,
    /// Why the snapshot stops before the newest event older than the
    /// window: something still open was started there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
}
