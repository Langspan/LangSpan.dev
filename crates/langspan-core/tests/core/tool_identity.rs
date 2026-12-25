use crate::records;

use langspan_core::{
    Command, Event, Lease, LeaseRelation, LeaseStatus, Outcome, SnapshotRecord, State, ToolResult,
    apply, decide,
};
use records::run;
use serde_json::{Value, json};

/// `state` as the stored snapshot holds it, without the named derived fields.
fn without(state: &State, derived: &[&str]) -> Value {
    let mut record = serde_json::to_value(SnapshotRecord::of(state)).unwrap();
    for field in derived {
        record.as_object_mut().unwrap().remove(*field);
        record["state"].as_object_mut().unwrap().remove(*field);
    }
    record
}

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob"])
}

fn identity() -> Value {
    json!({
        "operation_id": "op-1",
        "source": "claude-code",
        "tool": "Write",
        "input_digest": "a".repeat(64),
    })
}

fn command(value: Value) -> Command {
    serde_json::from_value(value).expect("versioned tool commands must be accepted")
}

fn admit(operation: Value) -> Command {
    command(json!({
        "op": "admit_tool", "session_id": "alice", "paths": ["src/api.rs"],
        "ttl_ms": 1000, "operation": operation,
    }))
}

fn observe(operation: Value) -> Command {
    command(json!({
        "op": "observe_tool", "session_id": "alice", "paths": ["src/api.rs"],
        "operation": operation, "result": "succeeded", "lease_id": "lease-a",
    }))
}

fn relation(outcome: &Outcome) -> String {
    let Outcome::Observed { observation } = outcome else {
        panic!("expected observation, got {outcome:?}")
    };
    serde_json::to_string(&observation.lease_relation).unwrap()
}

#[test]
fn admission_retains_the_complete_tool_identity() {
    let mut state = ready();
    let outcome = run(&mut state, "lease-a", admit(identity()), 10);
    let Outcome::Admitted { lease } = outcome else {
        panic!("expected admission")
    };
    let encoded = serde_json::to_value(&lease).unwrap();
    assert_eq!(encoded["operation"], identity());
    let replayed: Lease = serde_json::from_value(encoded).unwrap();
    assert_eq!(replayed, lease);
}

#[test]
fn tool_admission_uses_the_same_all_or_none_conflict_rules() {
    let mut state = ready();
    run(
        &mut state,
        "lease-b",
        Command::Admit {
            session_id: "bob".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 1000,
        },
        10,
    );
    let before = state.clone();
    let attempt = command(json!({
        "op": "admit_tool", "session_id": "alice", "paths": ["src/other.rs", "src/api.rs"],
        "ttl_ms": 1000, "operation": identity(),
    }));
    assert!(matches!(
        run(&mut state, "lease-a", attempt, 20),
        Outcome::Conflict { .. }
    ));
    assert_eq!(state.unsettled()["alice"].len(), 1);
    assert_eq!(
        without(&state, &["unsettled"]),
        without(&before, &["unsettled"])
    );
}

#[test]
fn every_changed_identity_field_is_an_input_mismatch_without_changing_authority() {
    let mut state = ready();
    run(&mut state, "lease-a", admit(identity()), 10);
    let before = state.clone();
    for (field, changed) in [
        ("operation_id", json!("op-2")),
        ("source", json!("codex")),
        ("tool", json!("Edit")),
        ("input_digest", json!("b".repeat(64))),
    ] {
        let mut different = identity();
        different[field] = changed;
        let outcome = run(
            &mut state,
            &format!("observe-{field}"),
            observe(different),
            20,
        );
        assert_eq!(relation(&outcome), "\"input_mismatch\"", "{field}");
        let derived = ["activity"];
        assert_eq!(
            without(&state, &derived),
            without(&before, &derived),
            "a mismatch is evidence, never authority"
        );
    }
}

#[test]
fn matching_tool_identity_keeps_current_expired_and_invalidated_relations() {
    let mut state = ready();
    run(&mut state, "lease-a", admit(identity()), 10);
    assert_eq!(
        relation(&run(&mut state, "obs-current", observe(identity()), 20)),
        "\"current\""
    );
    assert_eq!(
        relation(&run(&mut state, "obs-expired", observe(identity()), 1010)),
        "\"expired\""
    );
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    assert_eq!(
        relation(&run(&mut state, "obs-restart", observe(identity()), 20)),
        "\"invalidated\""
    );
}

#[test]
fn a_whole_report_records_its_versions_and_ends_only_its_own_current_admission() {
    let file = |path: &str| json!({"path": path, "state": {"type": "missing"}});
    let whole = |operation: Value, result: &str| {
        let mut value = serde_json::to_value(observe(operation)).unwrap();
        value["result"] = json!(result);
        value["written"] = json!([file("src/api.rs"), file("src/elsewhere.rs")]);
        command(value)
    };
    let mut other = identity();
    other["input_digest"] = json!("0".repeat(64));
    for (operation, result, versions, status) in [
        (identity(), "succeeded", 1, LeaseStatus::Completed),
        (identity(), "failed", 0, LeaseStatus::Completed),
        (other, "succeeded", 1, LeaseStatus::Active),
    ] {
        let mut state = ready();
        run(&mut state, "lease-a", admit(identity()), 10);
        let decided = decide(&state, &whole(operation, result), "obs", 20);
        let written = decided.events.iter().find_map(|event| match event {
            Event::SourceObserved { files, .. } => Some(files.len()),
            _ => None,
        });
        assert_eq!(written.unwrap_or(0), versions, "{result}");
        for event in &decided.events {
            apply(&mut state, event).unwrap();
        }
        assert_eq!(state.leases()["lease-a"].status, status, "{result}");
    }
}

#[test]
fn a_legacy_observation_cannot_downgrade_a_typed_admission() {
    let mut state = ready();
    run(&mut state, "lease-a", admit(identity()), 10);
    let legacy = Command::Observe {
        session_id: "alice".into(),
        operation_id: "op-1".into(),
        source: "claude-code".into(),
        tool: "Write".into(),
        paths: vec!["src/api.rs".into()],
        result: ToolResult::Succeeded,
        lease_id: Some("lease-a".into()),
    };
    assert_eq!(
        relation(&run(&mut state, "legacy-observation", legacy, 20)),
        "\"input_mismatch\""
    );
}

#[test]
fn a_typed_observation_cannot_inherit_an_untyped_admission() {
    let mut state = ready();
    run(
        &mut state,
        "lease-a",
        Command::Admit {
            session_id: "alice".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 1000,
        },
        10,
    );
    assert_eq!(
        relation(&run(
            &mut state,
            "typed-observation",
            observe(identity()),
            20
        )),
        "\"input_mismatch\""
    );
}

#[test]
fn invalid_tool_identity_is_rejected_before_authority_changes() {
    let state = ready();
    for (field, invalid) in [
        ("operation_id", json!("bad/id")),
        ("source", json!("")),
        ("tool", json!("x".repeat(129))),
        ("input_digest", json!("a".repeat(63))),
        ("input_digest", json!("a".repeat(65))),
        ("input_digest", json!("g".repeat(64))),
    ] {
        let mut invalid_identity = identity();
        invalid_identity[field] = invalid;
        for input in [admit(invalid_identity.clone()), observe(invalid_identity)] {
            let decision = decide(&state, &input, "invalid", 10);
            assert!(matches!(decision.outcome, Outcome::Error { .. }), "{field}");
            assert!(decision.events.is_empty());
        }
    }
    let mut extra = identity();
    extra["extra"] = json!(true);
    assert!(
        serde_json::from_value::<Command>(json!({
            "op": "admit_tool", "session_id": "alice", "paths": ["src/api.rs"],
            "ttl_ms": 1000, "operation": extra,
        }))
        .is_err()
    );
}

#[test]
fn legacy_lease_json_remains_unchanged_and_replayable() {
    let old = json!({
        "lease_id": "old", "session_id": "alice", "workspace_id": "work",
        "paths": ["src/api.rs"], "generation": 1, "expires_at_ms": 1000, "status": "active",
    });
    let lease: Lease = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&lease).unwrap(), old);
    let mut state = ready();
    apply(&mut state, &Event::LeaseGranted { lease }).unwrap();
    let outcome = run(
        &mut state,
        "legacy-observation",
        Command::Observe {
            session_id: "alice".into(),
            operation_id: "old-op".into(),
            source: "claude-code".into(),
            tool: "Edit".into(),
            paths: vec!["src/api.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: Some("old".into()),
        },
        20,
    );
    let Outcome::Observed { observation } = outcome else {
        panic!("expected observation")
    };
    assert_eq!(observation.lease_relation, LeaseRelation::Current);
}

#[test]
fn tool_command_wire_vectors_are_stable() {
    let vectors = [
        r#"{"op":"admit_tool","session_id":"alice","paths":["src/api.rs"],"ttl_ms":1000,"operation":{"operation_id":"op-1","source":"claude-code","tool":"Write","input_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#,
        r#"{"op":"observe_tool","session_id":"alice","operation":{"operation_id":"op-1","source":"claude-code","tool":"Write","input_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"paths":["src/api.rs"],"result":"succeeded","lease_id":"lease-a"}"#,
    ];
    for wire in vectors {
        let command: Command = serde_json::from_str(wire).unwrap();
        assert_eq!(serde_json::to_string(&command).unwrap(), wire);
    }
}
