//! The `composition_table` capability on the wire (ADR 0043, "The conflict
//! table"): a client without it is sent no `rebased_over`, no conflicting
//! change and no `conflict_table_loaded` event. Encoding only; no daemon runs.
use langspan::protocol::{
    Capabilities, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Response, encode_for, encode_with,
};
use langspan_core::{ChangeKind, Outcome, RecordedEvent, StaleKey, UnitKey};

fn without_composition_table() -> (Capabilities, Vec<String>) {
    let others: Vec<String> = Capabilities::ALL
        .names()
        .into_iter()
        .filter(|name| name != "composition_table" && name != "opaque_events")
        .collect();
    (
        Capabilities::negotiate(PROTOCOL_VERSION, Some(&others)),
        others,
    )
}

fn response(outcome: Outcome) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id: "r-1".into(),
        replayed: false,
        generation: 4,
        lease_valid: None,
        outcome,
    }
}

#[test]
fn what_a_write_was_rebased_over_reaches_only_a_client_with_composition_table() {
    let with = include_bytes!("../fixtures/capabilities/composition_table/with.json");
    let without = include_bytes!("../fixtures/capabilities/composition_table/without.json");
    let response: Response = serde_json::from_slice(with).unwrap();
    let all = Capabilities::ALL.names();
    assert_eq!(
        encode_with(Capabilities::ALL, Some(&all), &response).unwrap(),
        with
    );
    let (granted, others) = without_composition_table();
    assert_eq!(
        String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap(),
        String::from_utf8_lossy(without)
    );
    for version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION {
        let text = String::from_utf8(encode_for(version, &response).unwrap()).unwrap();
        assert!(!text.contains("rebased_over"), "{version}: {text}");
    }
}

#[test]
fn the_conflicting_change_reaches_only_a_client_with_composition_table() {
    let response = response(Outcome::StaleBase {
        stale: Vec::new(),
        keys: vec![StaleKey {
            key: UnitKey::Symbol {
                path: "src/store.rs".into(),
                symbol: vec!["Store".into(), "open".into()],
            },
            version: 3,
            hash: "2".repeat(64),
            outside_report: false,
            changed_by: Some("claude-code.alice".into()),
            change: Some(ChangeKind::SignatureChange),
            intent: Some("Split the store".into()),
        }],
    });
    let all = Capabilities::ALL.names();
    let text =
        String::from_utf8(encode_with(Capabilities::ALL, Some(&all), &response).unwrap()).unwrap();
    assert!(
        text.contains(r#""change":"signature_change","intent":"Split the store""#),
        "{text}"
    );
    let (granted, others) = without_composition_table();
    let text = String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap();
    assert!(!text.contains(r#""change":"#), "{text}");
    assert!(!text.contains(r#""intent":"#), "{text}");
    // The rest of the stale key is kept for a versioned_keys client.
    assert!(
        text.contains(r#""changed_by":"claude-code.alice""#),
        "{text}"
    );
}

#[test]
fn the_conflict_tables_record_is_left_out_of_an_older_clients_event_page() {
    let event = include_str!("../fixtures/conflict-table-loaded-event-v10.json");
    let response = response(Outcome::Events {
        events: vec![RecordedEvent {
            seq: 1,
            event: serde_json::from_str(event).unwrap(),
        }],
    });
    let (granted, others) = without_composition_table();
    let text = String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap();
    assert!(!text.contains("conflict_table_loaded"), "{text}");
    assert!(text.contains("\"withheld\":1"), "{text}");
    let all = Capabilities::ALL.names();
    let text =
        String::from_utf8(encode_with(Capabilities::ALL, Some(&all), &response).unwrap()).unwrap();
    assert!(text.contains("conflict_table_loaded"), "{text}");
}
