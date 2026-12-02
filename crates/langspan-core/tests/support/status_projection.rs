//! Issue #97. The same oracle can run against revisions on both sides of the fix.
use langspan_core::{Command, Event, Session, State, Workspace, apply, decide};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Each pair names a session and the final disposition of one distinct admission.
pub(super) fn check(rows: &[(u8, &str)]) {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    langspan_core::StatusRecord::Workspace {
        key: "w".into(),
        workspace: Workspace {
            workspace_id: "w".into(),
            root: "/project".into(),
            verified_overlaps: vec![],
        },
    }
    .apply(&mut state)
    .unwrap();
    let mut open = BTreeSet::new();
    let mut closed = BTreeMap::<String, usize>::new();
    for (index, &(owner, disposition)) in rows.iter().enumerate() {
        let id = format!("lease-{index}");
        let session = format!("session-{owner}");
        if !state.sessions().contains_key(session.as_str()) {
            langspan_core::StatusRecord::Session {
                key: session.clone(),
                session: Session {
                    session_id: session.clone(),
                    workspace_id: "w".into(),
                    generation: 1,
                    parent: None,
                    headless: false,
                },
            }
            .apply(&mut state)
            .unwrap();
        }
        // Read the stable wire fields so older records exercise their defaults.
        let lease = serde_json::from_value(json!({
            "generation": 1, "lease_id": id, "session_id": session, "workspace_id": "w",
            "expires_at_ms": if disposition == "expired" { 10 } else { 1000 },
            "paths": [format!("src/{index}.rs")], "status": disposition,
        }))
        .unwrap();
        langspan_core::StatusRecord::Lease {
            key: id.clone(),
            lease,
        }
        .apply(&mut state)
        .unwrap();
        if disposition == "active" {
            open.insert(id);
        } else {
            *closed.entry(session).or_default() += 1;
        }
    }
    let reply = decide(&state, &Command::Status, "status-read", 100);
    assert!(reply.events.is_empty());
    let wire = serde_json::to_value(reply.outcome).unwrap();
    let listed: BTreeSet<_> = wire["state"]["leases"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        listed, open,
        "default status must list precisely the open admissions"
    );
    let counts = wire["summary"]
        .get("closed_admissions")
        .cloned()
        .unwrap_or_else(|| json!({}));
    assert_eq!(
        counts,
        json!(closed),
        "every closed admission counts once for its owner"
    );
}

#[test]
fn one_completed_admission_is_counted_and_not_listed() {
    check(&[(0, "completed")]);
}

#[test]
fn all_dispositions_and_two_distinct_owners_are_reachable_in_the_view_fixture() {
    check(&[
        (0, "active"),
        (0, "completed"),
        (1, "expired"),
        (1, "invalidated"),
    ]);
    check(&[]);
}
