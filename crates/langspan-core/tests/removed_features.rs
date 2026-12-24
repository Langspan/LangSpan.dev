//! A log or snapshot that holds what a removed feature recorded still loads
//! and is read back whole, and what it recorded changes nothing.

use langspan_core::{
    Event, NoticeVia, Outcome, SessionActivity, SnapshotRecord, State, apply, decide,
};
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
        include_str!("../../../fixtures/wake-enabled-event-v10.json"),
        include_str!("../../../fixtures/wake-started-event-v10.json"),
        include_str!("../../../fixtures/wake-bound-event-v10.json"),
        include_str!("../../../fixtures/wake-answered-event-v10.json"),
        include_str!("../../../fixtures/wake-finished-event-v10.json"),
        include_str!("../../../fixtures/wake-failed-event-v10.json"),
        include_str!("../../../fixtures/wake-disabled-event-v10.json"),
        include_str!("../../../fixtures/keys-recorded-event-v10.json"),
        include_str!("../../../fixtures/conflict-table-loaded-event-v10.json"),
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

/// The between-steps watcher: the notices it told and the replies it counted
/// are in stored logs and snapshots.
#[test]
fn what_the_removed_watcher_recorded_still_reads() {
    let line = r#"{"type":"interface_notices_told","session_id":"alice","notice_ids":["n1"],"via":"between_steps"}"#;
    let event: Event = serde_json::from_str(line).unwrap();
    assert_eq!(serde_json::to_string(&event).unwrap(), line);

    let told = json!([{"notice_id": "n1", "via": "between_steps"}]);
    let mut stored =
        json!({"session_id": "alice", "generation": 1, "last_ms": 5, "notices_told": told});
    let clean = stored.clone();
    stored["stops"] = json!(3);
    stored["stopped_prompts"] = json!(["prompt-2", "prompt-1"]);
    let activity: SessionActivity = serde_json::from_value(stored).unwrap();
    assert_eq!(activity.notices_told[0].via, NoticeVia::BetweenSteps);
    assert_eq!(serde_json::to_value(&activity).unwrap(), clean);
}

/// `renamed_to` and `rebased_over`, which versioned keys left on a lease.
#[test]
fn a_stored_lease_keeps_the_fields_of_versioned_keys_and_holds_nothing_by_them() {
    let mut state = State::default();
    let regions = |name: &str| {
        json!([{"path": "a.rs", "digest": "1".repeat(64), "regions": [{"type": "symbol",
            "key": [name], "digest": "2".repeat(64), "start_line": 1, "end_line": 2}]}])
    };
    let lease = json!({"type": "lease_granted", "lease": {"lease_id": "l1", "session_id": "alice",
        "workspace_id": "app", "paths": ["a.rs"], "generation": 1, "expires_at_ms": 9000,
        "status": "active", "regions": regions("open"),
        "renamed_to": [{"type": "symbol", "path": "a.rs", "symbol": ["start"]}],
        "rebased_over": [{"key": {"type": "file", "path": "a.rs"}, "from_version": 1,
            "to_version": 2, "kind": "remove", "session_id": "bob"}]}});
    for line in [
        json!({"type": "booted", "generation": 1}),
        json!({"type": "workspace_registered",
            "workspace": {"workspace_id": "app", "root": "/repos/app"}}),
        json!({"type": "session_registered",
            "session": {"session_id": "alice", "workspace_id": "app", "generation": 1}}),
        json!({"type": "session_registered",
            "session": {"session_id": "bob", "workspace_id": "app", "generation": 1}}),
        lease.clone(),
    ] {
        let event: Event = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(serde_json::to_value(&event).unwrap(), line);
        apply(&mut state, &event).unwrap();
    }
    assert_eq!(
        serde_json::to_value(&state.leases()["l1"]).unwrap(),
        lease["lease"]
    );
    let admit = |name: &str| {
        let command = serde_json::from_value(json!({"op": "admit_tool", "session_id": "bob",
            "paths": ["a.rs"], "ttl_ms": 1000, "regions": regions(name),
            "operation": {"operation_id": name, "source": "t", "tool": "Edit",
                "input_digest": "3".repeat(64)},
            "base": [{"path": "a.rs", "state": {"type": "present", "digest": "1".repeat(64)}}]}))
        .unwrap();
        decide(&state, &command, name, 10).outcome
    };
    assert!(matches!(admit("open"), Outcome::Conflict { .. }));
    assert!(matches!(admit("start"), Outcome::Admitted { .. }));
}

#[test]
fn a_snapshot_with_versioned_keys_loads_without_them() {
    let clean = serde_json::to_value(SnapshotRecord::of(&State::default())).unwrap();
    let mut snapshot = clean.clone();
    snapshot["units"] = json!({"clock": 1, "records": {}, "bases": {"bob": []}});
    let read: SnapshotRecord = serde_json::from_value(snapshot).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), clean);
}
