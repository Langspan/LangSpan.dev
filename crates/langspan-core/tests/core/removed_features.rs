//! A log or snapshot that holds what a removed feature recorded still loads
//! and is read back whole, and what it recorded changes nothing.

use langspan_core::{Event, State, apply};
use serde_json::{Value, json};

#[test]
fn events_of_a_removed_feature_are_read_back_whole_and_change_nothing() {
    let mut state = State::default();
    for line in [
        r#"{"type":"booted","generation":1}"#,
        r#"{"type":"workspace_registered","workspace":{"workspace_id":"app","root":"/repos/app"}}"#,
    ] {
        apply(&mut state, &serde_json::from_str(line).unwrap()).unwrap();
    }
    let before = state.clone();
    for line in [
        include_str!("../../../../fixtures/wake-enabled-event-v10.json"),
        include_str!("../../../../fixtures/wake-started-event-v10.json"),
        include_str!("../../../../fixtures/wake-bound-event-v10.json"),
        include_str!("../../../../fixtures/wake-answered-event-v10.json"),
        include_str!("../../../../fixtures/wake-finished-event-v10.json"),
        include_str!("../../../../fixtures/wake-failed-event-v10.json"),
        include_str!("../../../../fixtures/wake-disabled-event-v10.json"),
    ] {
        let event: Event = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_string(&event).unwrap(), line.trim_end());
        apply(&mut state, &event).unwrap();
    }
    assert_eq!(state, before);
}

#[test]
fn a_snapshot_with_a_removed_feature_loads_without_it() {
    let mut snapshot: Value = serde_json::to_value(State::default()).unwrap();
    let clean = snapshot.clone();
    snapshot["wakes"] =
        json!({"app": {"setting": {"host": "claude-code"}, "starts": [{"at_ms": 1}]}});
    let state: State = serde_json::from_value(snapshot).unwrap();
    assert_eq!(serde_json::to_value(&state).unwrap(), clean);
}
