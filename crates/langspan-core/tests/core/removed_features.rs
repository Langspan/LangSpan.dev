//! A stored log and snapshot that hold what removed features recorded still
//! load. The log is the replay fixture, which holds every event type; a cut
//! moves its names from `LEAVING` to the lists of what is `GONE`.

use std::collections::BTreeSet;

use langspan_core::{
    Event, NoticeVia, Outcome, SessionActivity, SnapshotRecord, State, apply, decide,
};
use serde_json::{Value, json};

/// Read back whole, and change nothing.
const GONE: [&str; 28] = [
    "conflict_table_loaded",
    "example_recorded",
    "example_retired",
    "example_shown",
    "git_trouble_observed",
    "keys_recorded",
    "presence_observed",
    "presence_set",
    "read_outlined",
    "remote_disabled",
    "remote_enabled",
    "remote_forgotten",
    "remote_message_delivered",
    "remote_observed",
    "remote_published",
    "remote_withdrawn",
    "reserved",
    "session_limited",
    "trail_recorded",
    "trail_taken",
    "usage_recorded",
    "wake_answered",
    "wake_bound",
    "wake_disabled",
    "wake_enabled",
    "wake_failed",
    "wake_finished",
    "wake_started",
];

/// Of features to be removed: read back whole, and still applied.
const LEAVING: [&str; 2] = ["policy_set", "refusal_settled"];

/// What a removed feature kept in a snapshot: where, one value, and whether
/// the snapshot written next still holds it.
fn snapshot_fields() -> [(&'static str, Value, bool); 21] {
    let intent = json!([{"kind": "rename", "symbol": "send", "to": "transmit"}]);
    let trail = json!({"work": [{"session_id": "alice", "workspace_id": "work", "at_ms": 5,
        "generation": 1, "summary": "a task", "read": ["src/api.rs"], "taken_by": "dana"}]});
    let link = json!({"workspace_id": "work", "remote": "origin", "participant": "a",
        "name": "Alice", "share_task": true, "sequence": 1, "signature": "s", "enabled": true,
        "withdrawn": false});
    let claim = json!({"key": "adr", "number": 40, "scope": "repo", "session_id": "bob",
        "workspace_id": "work", "at_ms": 12});
    [
        (
            "/state/wakes",
            json!({"work": {"starts": [{"at_ms": 1}]}}),
            false,
        ),
        ("/examples", json!({"work": []}), false),
        (
            "/example_offers",
            json!({"work": {"example-1": ["bob"]}}),
            false,
        ),
        ("/conflict_waits", json!({"work": 400}), true),
        ("/trails", trail, false),
        ("/state/remote_links", json!({"work": link}), false),
        (
            "/state/remote_peers",
            json!({"work:b": {"workspace_id": "work", "publication": {"participant": "b",
                "name": "Bob", "sequence": 3, "work": []}, "received_ms": 5, "generation": 1}}),
            false,
        ),
        (
            "/state/remote_sent",
            json!({"work": [{"message_id": "m-1", "text": "x", "at_ms": 5}]}),
            false,
        ),
        (
            "/state/remote_delivered",
            json!({"work:b:m-1": ["bob"]}),
            false,
        ),
        (
            "/reported_writes",
            json!({"work": {"src/api.rs": 5}}),
            false,
        ),
        (
            "/unsettled",
            json!({"bob": [{"kind": "conflict", "paths": ["src/a.rs"], "at_ms": 5}]}),
            true,
        ),
        (
            "/state/reservations",
            json!({"repo": {"adr": {"claims": [claim], "highest": 40}}}),
            false,
        ),
        (
            "/state/activity/alice/outlined",
            json!([{"path": "src/big.rs", "digest": "3".repeat(64)}]),
            false,
        ),
        ("/state/activity/alice/briefed", json!("9f86d081"), false),
        (
            "/state/activity/alice/limited",
            json!({"kind": "rate_limit", "at_ms": 5}),
            false,
        ),
        (
            "/state/activity/alice/looking",
            json!([{"path": "src/api.rs", "kind": "search", "at_ms": 5}]),
            false,
        ),
        (
            "/state/presence",
            json!({"bob": {"shown": false, "window_ms": 60000}}),
            false,
        ),
        (
            "/path_refusals",
            json!([{"workspace_id": "main", "paths": ["src/api.rs"], "at_ms": 5, "generation": 1}]),
            false,
        ),
        ("/state/intents/typed/parts", intent, false),
        ("/state/intents/typed/changes", json!(["http.api"]), false),
        ("/state/intents/typed/reads", json!(["db.schema"]), false),
    ]
}

fn put(value: &mut Value, pointer: &str, field: Value) {
    let (parent, name) = pointer.rsplit_once('/').unwrap();
    value.pointer_mut(parent).expect(pointer)[name] = field;
}

fn load(line: &str) -> Event {
    serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"))
}

#[test]
fn a_log_and_snapshot_with_what_removed_features_kept_still_load() {
    let mut state = State::default();
    let mut seen = BTreeSet::new();
    for line in include_str!("../fixtures/replay/events.jsonl").lines() {
        let raw: Value = serde_json::from_str(line).unwrap();
        let name = raw["type"].as_str().unwrap().to_string();
        for (kind, pointer, field) in [
            (
                "intent_set",
                "/intent/parts",
                json!([{"kind": "remove", "symbol": "send"}]),
            ),
            ("intent_set", "/intent/changes", json!(["http.api"])),
            ("intent_set", "/intent/reads", json!(["db.schema"])),
            ("landed", "/landing/adapted", json!(["4".repeat(40)])),
            ("briefing_delivered", "/paths", json!(["src/api.rs"])),
            ("briefing_delivered", "/signature", json!("9f86d081")),
            ("message_sent", "/message/remote", json!(true)),
        ] {
            if kind == name {
                let mut older = raw.clone();
                put(&mut older, pointer, field);
                apply(&mut state.clone(), &load(&older.to_string())).expect(pointer);
            }
        }
        let event = load(line);
        assert_eq!(serde_json::to_string(&event).unwrap(), line);
        let before = state.clone();
        apply(&mut state, &event).unwrap_or_else(|e| panic!("{e}: {line}"));
        if GONE.contains(&name.as_str()) {
            assert_eq!(state, before, "{name} changes nothing");
        }
        seen.insert(name);
    }
    for name in GONE.iter().chain(&LEAVING) {
        assert!(seen.contains(*name), "the log holds a {name}");
    }

    let mut stored = serde_json::to_value(SnapshotRecord::of(&state)).unwrap();
    let typed = json!({"session_id": "typed", "workspace_id": "work", "paths": [],
        "summary": "rename send", "generation": 1});
    put(&mut stored, "/state/intents/typed", typed);
    for (pointer, field, _) in snapshot_fields() {
        put(&mut stored, pointer, field);
    }
    let read: SnapshotRecord = serde_json::from_value(stored).unwrap();
    let written = serde_json::to_value(SnapshotRecord::of(&read.into_state())).unwrap();
    for (pointer, field, kept) in snapshot_fields() {
        let expected = kept.then_some(field);
        assert_eq!(written.pointer(pointer), expected.as_ref(), "{pointer}");
    }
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
