//! `WorkspaceId` and `SessionId` (issue #369): typed keys for the `State`
//! registries that keep the wire and store forms of a plain string.
//! In-process; the golden stores and vectors guard the formats end to end.

use langspan_core::{SessionId, State, WorkspaceId};
use serde_json::json;

#[test]
fn each_id_is_a_plain_json_string() {
    let workspace = WorkspaceId::from("w1");
    let session = SessionId::from("s1");
    assert_eq!(serde_json::to_value(&workspace).unwrap(), json!("w1"));
    assert_eq!(serde_json::to_value(&session).unwrap(), json!("s1"));
    assert_eq!(
        serde_json::from_value::<WorkspaceId>(json!("w1")).unwrap(),
        workspace
    );
    assert_eq!(
        serde_json::from_value::<SessionId>(json!("s1")).unwrap(),
        session
    );
    assert!(serde_json::from_value::<SessionId>(json!(1)).is_err());
}

#[test]
fn the_registries_are_keyed_by_their_id_and_read_by_a_str() {
    let state: State = serde_json::from_value(json!({
        "generation": 1,
        "workspaces": {"w1": {"workspace_id": "w1", "root": "/w1"}},
        "sessions": {},
        "intents": {},
        "leases": {},
    }))
    .unwrap();
    let key: &WorkspaceId = state.workspaces().keys().next().unwrap();
    assert_eq!(key.as_str(), "w1");
    assert!(state.workspaces().contains_key("w1"));
    let owned = String::from("w1");
    assert!(state.workspaces().contains_key(&owned));
    let _: Option<&SessionId> = state.sessions().keys().next();
    // A map keyed by ID writes the same object a `String` key did.
    let again = serde_json::to_value(&state).unwrap();
    assert_eq!(again["workspaces"]["w1"]["root"], json!("/w1"));
}

#[test]
fn an_id_orders_as_its_string_does() {
    let mut ids: Vec<SessionId> = ["b", "a", "aa"].map(SessionId::from).to_vec();
    ids.sort();
    let sorted: Vec<&str> = ids.iter().map(SessionId::as_str).collect();
    assert_eq!(sorted, ["a", "aa", "b"]);
}
