//! The stores release 0.70.0 wrote (`tests/fixtures/store-0.70.0/`, ADR
//! 0015) replayed through the core: each store's events fold to the state
//! committed beside it, `<store>.state.json`. The events are applied as the
//! store recovers them, in sequence order, with the core's `apply`; opening a
//! `Store` would add a boot stamped with this run's clock. A change to the
//! state is accepted as tests/support/snapshot.rs says.

// Shared with the core's replay test, which uses `check`; this one compares
// every store before failing, with `differs`.
#[allow(dead_code)]
#[path = "../crates/langspan-core/tests/support/snapshot.rs"]
mod snapshot;

use langspan_core::{Event, State, apply};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// `store`'s events folded into a state. The store is opened read-only and
/// never written: the fixture stays as its release left it.
fn replay(store: &Path) -> State {
    let name = store.display();
    let connection = Connection::open_with_flags(store, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("{name} does not open: {e}"));
    let mut statement = connection
        .prepare("SELECT seq, event_json FROM events ORDER BY seq")
        .unwrap_or_else(|e| panic!("{name} has no event log: {e}"));
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap_or_else(|e| panic!("{name}: the events cannot be read: {e}"));
    let mut state = State::default();
    for row in rows {
        let (seq, json) = row.unwrap_or_else(|e| panic!("{name}: an event cannot be read: {e}"));
        let event: Event = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("{name}: event {seq} does not parse: {e}"));
        apply(&mut state, &event)
            .unwrap_or_else(|e| panic!("{name}: event {seq} does not apply: {e}"));
    }
    state
}

#[test]
fn every_golden_store_replays_to_its_committed_state() {
    let stores = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-0.70.0");
    let differences: Vec<String> = ["alice", "bob"]
        .iter()
        .filter_map(|name| {
            let store = stores.join(format!("{name}.sqlite3"));
            let snapshot = store.with_extension("state.json");
            snapshot::differs(&snapshot, &snapshot::state_json(&replay(&store)))
        })
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n\n"));
}
