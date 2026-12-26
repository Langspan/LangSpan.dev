use std::sync::atomic::{AtomicU64, Ordering};

static INTERNAL_REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_request_seq() -> u64 {
    INTERNAL_REQUEST_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub fn internal_request_id(kind: &str, generation: u64, now_ms: u64) -> String {
    format!("{kind}-{generation}-{now_ms}-{}", next_request_seq())
}

pub fn coordinator_wire_id(kind: &str, fields: &[&str]) -> String {
    let seq = next_request_seq().to_string();
    let mut all = Vec::with_capacity(fields.len() + 1);
    all.extend_from_slice(fields);
    all.push(&seq);
    crate::ids::wire_id(kind, &all)
}
