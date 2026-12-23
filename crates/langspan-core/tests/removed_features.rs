//! A log or snapshot that holds what a removed feature recorded still loads,
//! and what it recorded changes nothing.

use langspan_core::{Event, State, apply};
use serde_json::{Value, json};

#[test]
fn events_of_a_removed_feature_load_and_change_nothing() {
    let mut state = State::default();
    for line in [
        r#"{"type":"booted","generation":1}"#,
        r#"{"type":"workspace_registered","workspace":{"workspace_id":"app","root":"/repos/app"}}"#,
    ] {
        apply(&mut state, &serde_json::from_str(line).unwrap()).unwrap();
    }
    let before = state.clone();
    for line in [
        r#"{"type":"wake_enabled","workspace_id":"app","setting":{"host":"claude-code","path":"/bin/claude","after_s":60,"max_per_day":4,"run_limit_s":1800}}"#,
        r#"{"type":"wake_bound","workspace_id":"app","wake_id":"wake-1","session_id":"s"}"#,
        r#"{"type":"wake_disabled","workspace_id":"app"}"#,
    ] {
        let event: Event = serde_json::from_str(line).unwrap();
        assert_eq!(event, Event::Removed, "{line}");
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
