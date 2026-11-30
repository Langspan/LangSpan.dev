//! Issue #413: a client reads an event type it does not know as an opaque
//! event, so a page keeps every event it was sent (ADR 0015); a client
//! without `opaque_events` is still sent only what it can read. Pure
//! parsing and encoding of committed vectors: no daemon, socket or
//! repository.

use langspan::protocol::{Capabilities, Response, encode_with};
use langspan_core::{Event, Outcome};
use serde_json::Value;

fn page() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::read_to_string(path.join("opaque-events-page-v10.json")).unwrap()
}

#[test]
fn an_unknown_type_and_an_unreadable_known_one_read_as_opaque_in_order() {
    let response: Response = serde_json::from_str(&page()).unwrap();
    let Outcome::Events { events } = response.outcome else {
        panic!("not an events page");
    };
    let read: Vec<(u64, &Event)> = events.iter().map(|e| (e.seq, &e.event)).collect();
    assert_eq!(
        read.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
        [7, 8, 9]
    );
    assert_eq!(
        read[0].1,
        &Event::Opaque {
            name: "from_a_later_build".into()
        }
    );
    // A known type carrying a field this build lacks is opaque too, by name.
    assert_eq!(
        read[1].1,
        &Event::Opaque {
            name: "told_forgotten".into()
        }
    );
    assert!(matches!(read[2].1, Event::SessionSeen { .. }));
}

#[test]
fn an_event_with_no_type_is_still_an_error() {
    let mut wire: Value = serde_json::from_str(&page()).unwrap();
    wire["outcome"]["events"][0]["event"] = serde_json::json!({"at_ms": 1});
    assert!(serde_json::from_value::<Response>(wire).is_err());
}

#[test]
fn the_store_reads_events_strictly_and_never_an_opaque_one() {
    assert!(serde_json::from_str::<Event>(r#"{"type":"from_a_later_build"}"#).is_err());
    assert!(serde_json::from_str::<Event>(r#"{"type":"opaque","name":"x"}"#).is_err());
    let mut state = langspan_core::State::default();
    let opaque = Event::Opaque { name: "x".into() };
    let error = langspan_core::apply(&mut state, &opaque).unwrap_err();
    assert_eq!(error.code, "unreadable_event");
}

/// Issue #244: a wait refused for a file that could no longer be read is a
/// `write_waited` result no frozen version reads, so only a client naming
/// `unreadable_waits` gets it; the other results go to every client.
#[test]
fn an_unreadable_wait_is_sent_only_to_a_client_that_reads_its_result() {
    let waited = |seq: u64, result: &str| {
        serde_json::json!({"seq": seq, "event": {"type": "write_waited", "session_id": "s1",
            "workspace_id": "app", "paths": ["a.rs"], "holder_session_id": "s2",
            "waited_ms": 300, "result": result, "at_ms": 5, "generation": 1}})
    };
    let wire = serde_json::json!({"version": 10, "request_id": "events-1", "replayed": false,
        "generation": 1, "lease_valid": null, "outcome": {"type": "events",
        "events": [waited(1, "refused_stale"), waited(2, "refused_unreadable")]}});
    let response: Response = serde_json::from_value(wire).unwrap();
    // A version 10 client, naming what that version has and `extra`.
    let results = |extra: &[&str]| -> Vec<Value> {
        let mut named = Capabilities::negotiate(10, None).names();
        named.extend(extra.iter().map(|name| name.to_string()));
        let granted = Capabilities::negotiate(10, Some(&named));
        let page: Value =
            serde_json::from_slice(&encode_with(granted, Some(&named), &response).unwrap())
                .unwrap();
        let events = page["outcome"]["events"].as_array().unwrap();
        events
            .iter()
            .map(|e| e["event"]["result"].clone())
            .collect()
    };
    assert_eq!(results(&[]), ["refused_stale"]);
    assert_eq!(
        results(&["unreadable_waits"]),
        ["refused_stale", "refused_unreadable"]
    );
}

/// A page of a type that needs `outline_reads`, as a daemon holds it.
fn daemon_page() -> Response {
    let wire = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/events-response-v10.json"),
    )
    .unwrap();
    serde_json::from_str(&wire).unwrap()
}

fn sent(named: &[&str]) -> Value {
    let named: Vec<String> = named.iter().map(|name| name.to_string()).collect();
    let granted = Capabilities::negotiate(10, Some(&named));
    let bytes = encode_with(granted, Some(&named), &daemon_page()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn a_client_with_opaque_events_is_sent_every_event_and_told_none_were_withheld() {
    let page = sent(&["opaque_events", "withheld_events"]);
    assert_eq!(page["outcome"]["events"].as_array().unwrap().len(), 2);
    assert!(page.get("withheld").is_none(), "{page}");
}

#[test]
fn a_client_without_it_is_still_sent_only_what_it_reads() {
    let page = sent(&["withheld_events"]);
    assert!(page["outcome"]["events"].as_array().unwrap().is_empty());
    assert_eq!(page["withheld"], 2, "{page}");
}

/// Issue #739: a held landing is a `write_refused` event of a kind no
/// frozen version reads, so only a client naming `landing_held` gets it;
/// the other kinds go to every client as before.
#[test]
fn a_held_landing_is_sent_only_to_a_client_that_reads_its_kind() {
    let refused = |seq: u64, kind: &str| {
        serde_json::json!({"seq": seq, "event": {"type": "write_refused", "session_id": "s1",
            "workspace_id": "app", "kind": kind, "paths": ["a.rs"], "at_ms": 5, "generation": 1}})
    };
    let wire = serde_json::json!({"version": 10, "request_id": "events-1", "replayed": false,
        "generation": 1, "lease_valid": null, "outcome": {"type": "events",
        "events": [refused(1, "commit_held"), refused(2, "landing_held"), refused(3, "rename_held")]}});
    let response: Response = serde_json::from_value(wire).unwrap();
    let kinds = |named: &[&str]| -> Vec<Value> {
        let named: Vec<String> = named.iter().map(|name| name.to_string()).collect();
        let granted = Capabilities::negotiate(10, Some(&named));
        let page: Value =
            serde_json::from_slice(&encode_with(granted, Some(&named), &response).unwrap())
                .unwrap();
        let events = page["outcome"]["events"].as_array().unwrap();
        events.iter().map(|e| e["event"]["kind"].clone()).collect()
    };
    assert_eq!(kinds(&[]), ["commit_held"]);
    assert_eq!(kinds(&["landing_held"]), ["commit_held", "landing_held"]);
    // Issue #810: a held rename likewise, only to a client naming its kind.
    assert_eq!(kinds(&["rename_held"]), ["commit_held", "rename_held"]);
}

/// Issue #881: a notice told by holding a write is a delivery no frozen
/// version reads, so only a client naming `interface_held` gets it.
#[test]
fn a_notice_told_by_a_hold_is_sent_only_to_a_client_that_reads_it() {
    let told = |seq: u64, via: &str| {
        serde_json::json!({"seq": seq, "event": {"type": "interface_notices_told",
            "session_id": "s1", "notice_ids": ["n1"], "via": via}})
    };
    let wire = serde_json::json!({"version": 10, "request_id": "events-1", "replayed": false,
        "generation": 1, "lease_valid": null, "outcome": {"type": "events",
        "events": [told(1, "between_steps"), told(2, "admission")]}});
    let response: Response = serde_json::from_value(wire).unwrap();
    // Version 10's capabilities, which read `between_steps`, and `extra`.
    let vias = |extra: &[&str]| -> Vec<Value> {
        let mut named = Capabilities::negotiate(10, None).names();
        named.extend(extra.iter().map(|name| name.to_string()));
        let granted = Capabilities::negotiate(10, Some(&named));
        let page: Value =
            serde_json::from_slice(&encode_with(granted, Some(&named), &response).unwrap())
                .unwrap();
        let events = page["outcome"]["events"].as_array().unwrap();
        events.iter().map(|e| e["event"]["via"].clone()).collect()
    };
    assert_eq!(vias(&[]), ["between_steps"]);
    assert_eq!(vias(&["interface_held"]), ["between_steps", "admission"]);
}
