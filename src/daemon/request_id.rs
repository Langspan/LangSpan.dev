//! Monotonic coordinator-generated request and wake IDs (S14).

use std::sync::atomic::{AtomicU64, Ordering};

static INTERNAL_REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// Returns the next monotonic sequence number for coordinator-generated
/// request and wake IDs.
fn next_request_seq() -> u64 {
    INTERNAL_REQUEST_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Builds a unique coordinator request ID (or wake ID) for `kind` in
/// `generation` at `now_ms`, appending a monotonic sequence number so calls in
/// the same millisecond never collide.
pub fn internal_request_id(kind: &str, generation: u64, now_ms: u64) -> String {
    format!("{kind}-{generation}-{now_ms}-{}", next_request_seq())
}

/// Builds a unique request ID for a wake lifecycle step of `wake_id` at
/// `now_ms`.
pub fn wake_step_request_id(wake_id: &str, now_ms: u64) -> String {
    format!("{wake_id}-{now_ms}-{}", next_request_seq())
}

/// Builds a unique `lsh1-<kind>-<hex>` request ID for internal coordinator
/// requests carrying variable-length or user-provided fields, appending a
/// monotonic sequence number.
pub fn coordinator_wire_id(kind: &str, fields: &[&str]) -> String {
    let seq = next_request_seq().to_string();
    let mut all = Vec::with_capacity(fields.len() + 1);
    all.extend_from_slice(fields);
    all.push(&seq);
    crate::ids::wire_id(kind, &all)
}
