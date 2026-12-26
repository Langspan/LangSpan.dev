use serde::Serialize;

pub const MIN_RETENTION_DAYS: u32 = 7;
pub const MAX_RETENTION_DAYS: u32 = 3650;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CompactionReport {
    pub keep_days: u32,
    pub cutoff_ms: u64,
    pub snapshot_seq: Option<u64>,
    pub events: u64,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub receipts: u64,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
}
