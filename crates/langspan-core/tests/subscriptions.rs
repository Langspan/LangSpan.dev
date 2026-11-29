//! Which committed events a subscription delivers (ADR 0043, "Transport";
//! issue #628). In process against the core: no coordinator, store or
//! socket.

use langspan_core::{
    Event, KeyPattern, Lease, MAX_KEYS, MAX_SUBSCRIPTION_DEPTH, MISSING, PathRegions, RecordedKey,
    Region, Subscription, UnitKey,
};

fn file(path: &str) -> UnitKey {
    UnitKey::File { path: path.into() }
}

fn symbol(path: &str, names: &[&str]) -> UnitKey {
    UnitKey::Symbol {
        path: path.into(),
        symbol: names.iter().map(|name| (*name).into()).collect(),
    }
}

fn watching(keys: Vec<KeyPattern>) -> Subscription {
    Subscription {
        workspace_id: "app".into(),
        session_id: "bob".into(),
        keys,
        dependents: Vec::new(),
    }
}

/// From JSON, so a field added to `Lease` with a default needs no edit.
fn lease(session: &str, paths: &[&str], regions: Vec<PathRegions>) -> Event {
    let lease: Lease = serde_json::from_value(serde_json::json!({
        "lease_id": "l1",
        "session_id": session,
        "workspace_id": "app",
        "paths": paths,
        "generation": 1,
        "expires_at_ms": 10,
        "status": "active",
        "regions": regions,
    }))
    .unwrap();
    Event::LeaseGranted { lease }
}

/// A write `session` reported to `key` in `workspace`, or with `refused`
/// what a refusal told it.
fn recorded(workspace: &str, session: &str, key: UnitKey, refused: bool) -> Event {
    Event::KeysRecorded {
        workspace_id: workspace.into(),
        session_id: session.into(),
        refused,
        keys: vec![RecordedKey {
            key,
            hash: MISSING.into(),
            version: 1,
            kind: None,
        }],
    }
}

fn reported(session: &str, key: UnitKey) -> Event {
    recorded("app", session, key, false)
}

fn exact(key: UnitKey) -> KeyPattern {
    KeyPattern { key, below: false }
}

fn below(key: UnitKey) -> KeyPattern {
    KeyPattern { key, below: true }
}

#[test]
fn a_peers_change_to_the_key_or_one_enclosing_it_is_delivered() {
    let open = watching(vec![exact(symbol("src/store.rs", &["Store", "open"]))]);
    for changed in [
        symbol("src/store.rs", &["Store", "open"]),
        symbol("src/store.rs", &["Store"]),
        file("src/store.rs"),
    ] {
        assert!(
            open.delivers(&reported("alice", changed.clone())),
            "{changed}"
        );
    }
    for unrelated in [
        symbol("src/store.rs", &["Store", "close"]),
        symbol("src/store.rs", &["Store", "open", "inner"]),
        file("src/other.rs"),
    ] {
        assert!(
            !open.delivers(&reported("alice", unrelated.clone())),
            "{unrelated}"
        );
    }
}

#[test]
fn below_adds_every_key_the_pattern_encloses() {
    let store = watching(vec![below(symbol("src/store.rs", &["Store"]))]);
    assert!(store.delivers(&reported(
        "alice",
        symbol("src/store.rs", &["Store", "open"])
    )));
    assert!(!store.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
    let whole = watching(vec![below(file("src/store.rs"))]);
    assert!(whole.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
    let file_only = watching(vec![exact(file("src/store.rs"))]);
    assert!(!file_only.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
}

#[test]
fn the_subscribers_own_change_and_another_workspaces_are_not_delivered() {
    let whole = watching(vec![below(file("src/a.rs"))]);
    assert!(whole.delivers(&reported("alice", file("src/a.rs"))));
    assert!(!whole.delivers(&reported("bob", file("src/a.rs"))));
    assert!(!whole.delivers(&recorded("app-2", "alice", file("src/a.rs"), false)));
}

/// With `refused`, the event records what a refusal told its session: no
/// key changed, so no subscriber is told.
#[test]
fn what_a_refusal_told_a_peer_is_not_delivered() {
    let whole = watching(vec![below(file("src/a.rs"))]);
    assert!(!whole.delivers(&recorded("app", "alice", file("src/a.rs"), true)));
}

#[test]
fn an_admission_touches_its_symbols_or_else_the_whole_file() {
    let close = watching(vec![exact(symbol("src/a.rs", &["close"]))]);
    let held = |regions: Vec<Region>| {
        lease(
            "alice",
            &["src/a.rs"],
            vec![PathRegions {
                path: "src/a.rs".into(),
                digest: "d".into(),
                regions,
            }],
        )
    };
    let open = Region::Symbol {
        key: vec!["open".into()],
        digest: "d".into(),
        start_line: 1,
        end_line: 2,
    };
    let lines = Region::Lines {
        start_line: 4,
        end_line: 5,
    };
    assert!(!close.delivers(&held(vec![open.clone()])));
    assert!(close.delivers(&held(vec![open, lines.clone()])));
    assert!(close.delivers(&held(vec![lines])));
    assert!(close.delivers(&lease("alice", &["src/a.rs"], Vec::new())));
    assert!(!close.delivers(&lease("alice", &["src/b.rs"], Vec::new())));
}

#[test]
fn a_dependent_file_counts_whole_and_an_event_without_keys_never() {
    let mut subscription = watching(vec![exact(symbol("src/a.rs", &["open"]))]);
    subscription.dependents.push("src/caller.rs".into());
    assert!(subscription.delivers(&reported("alice", symbol("src/caller.rs", &["run"]))));
    assert!(!subscription.delivers(&Event::Booted { generation: 1 }));
}

#[test]
fn validation_bounds_the_keys_and_the_depth() {
    let many = watching((0..=MAX_KEYS).map(|_| exact(file("src/a.rs"))).collect());
    assert_eq!(many.validate(0).unwrap_err().code, "invalid_subscription");
    assert_eq!(
        watching(Vec::new()).validate(0).unwrap_err().code,
        "invalid_subscription"
    );
    let one = watching(vec![exact(file("src/a.rs"))]);
    assert!(one.validate(MAX_SUBSCRIPTION_DEPTH).is_ok());
    assert_eq!(one.validate(3).unwrap_err().code, "invalid_subscription");
    assert_eq!(
        watching(vec![exact(file("../a.rs"))])
            .validate(0)
            .unwrap_err()
            .code,
        "invalid_path"
    );
    assert!(
        watching(vec![exact(symbol("src/a.rs", &[]))])
            .validate(0)
            .is_err()
    );
}

/// An intent of `session` on `paths` in `workspace`, from JSON so a field
/// added to `Intent` with a default needs no edit.
fn intent(workspace: &str, session: &str, paths: &[&str]) -> langspan_core::Intent {
    serde_json::from_value(serde_json::json!({
        "session_id": session,
        "workspace_id": workspace,
        "paths": paths,
        "summary": "plan",
        "generation": 1,
    }))
    .unwrap()
}

#[test]
fn an_intent_reaches_the_subscribers_of_its_files_only() {
    let on_a = watching(vec![KeyPattern {
        key: file("src/a.rs"),
        below: false,
    }]);
    let on_b = watching(vec![KeyPattern {
        key: file("src/b.rs"),
        below: false,
    }]);
    let below = watching(vec![KeyPattern {
        key: symbol("src/a.rs", &["run"]),
        below: true,
    }]);
    let plan = intent("app", "alice", &["src/a.rs"]);
    assert!(on_a.delivers_intent(&plan));
    assert!(!on_b.delivers_intent(&plan));
    // A symbol key of the file sees its file's intent.
    assert!(below.delivers_intent(&plan));
    // Not another workspace, and not the subscriber's own intent.
    assert!(!on_a.delivers_intent(&intent("other", "alice", &["src/a.rs"])));
    assert!(!on_a.delivers_intent(&intent("app", "bob", &["src/a.rs"])));
}
