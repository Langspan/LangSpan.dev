//! The `versioned_keys` capability on the wire (ADR 0043, "The unit"): what
//! a client or daemon without it is sent. Encoding only; no daemon runs.
use langspan::protocol::{
    Capabilities, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Request, Response, encode, encode_for,
    encode_with, fits_with, for_capabilities,
};
use langspan_core::{Command, Outcome, RecordedEvent};

fn without_versioned_keys() -> (Capabilities, Vec<String>) {
    without(&["versioned_keys"])
}

fn without(lacking: &[&str]) -> (Capabilities, Vec<String>) {
    let others: Vec<String> = Capabilities::ALL
        .names()
        .into_iter()
        .filter(|name| !lacking.contains(&name.as_str()))
        .collect();
    (
        Capabilities::negotiate(PROTOCOL_VERSION, Some(&others)),
        others,
    )
}

#[test]
fn a_leases_renamed_names_reach_only_a_client_with_versioned_keys() {
    let with = include_bytes!("../fixtures/capabilities/versioned_keys/with.json");
    let without = include_bytes!("../fixtures/capabilities/versioned_keys/without.json");
    let response: Response = serde_json::from_slice(with).unwrap();
    let all = Capabilities::ALL.names();
    assert_eq!(
        encode_with(Capabilities::ALL, Some(&all), &response).unwrap(),
        with
    );
    let (granted, others) = without_versioned_keys();
    assert_eq!(
        String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap(),
        String::from_utf8_lossy(without)
    );
    for version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION {
        let text = String::from_utf8(encode_for(version, &response).unwrap()).unwrap();
        assert!(!text.contains("renamed_to"), "{version}: {text}");
    }
}

#[test]
fn a_key_record_is_left_out_of_an_older_clients_event_page() {
    let event = include_str!("../fixtures/keys-recorded-event-v10.json");
    let response = Response {
        version: PROTOCOL_VERSION,
        request_id: "events-1".into(),
        replayed: false,
        generation: 4,
        lease_valid: None,
        outcome: Outcome::Events {
            events: vec![RecordedEvent {
                seq: 1,
                event: serde_json::from_str(event).unwrap(),
            }],
        },
    };
    // A client with `opaque_events` reads any type, so only one without it
    // is sent the page without the record.
    let (granted, others) = without(&["versioned_keys", "opaque_events"]);
    let text = String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap();
    assert!(!text.contains("keys_recorded"), "{text}");
    assert!(text.contains("\"withheld\":1"), "{text}");
    let (granted, others) = without_versioned_keys();
    let text = String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap();
    assert!(text.contains("keys_recorded"), "{text}");
    let all = Capabilities::ALL.names();
    let text =
        String::from_utf8(encode_with(Capabilities::ALL, Some(&all), &response).unwrap()).unwrap();
    assert!(text.contains("keys_recorded"), "{text}");
}

#[test]
fn a_daemon_without_versioned_keys_decides_the_admission_per_file_and_is_sent_no_report() {
    let wire = include_bytes!("../fixtures/capabilities/versioned_keys/request.json");
    let request: Request = serde_json::from_slice(wire).unwrap();
    assert_eq!(encode(&request).unwrap(), wire);
    let (granted, _) = without_versioned_keys();
    // The admission still fits: without its keys it is decided per file.
    assert!(fits_with(granted, &request.command));
    let mut sent = request.command.clone();
    for_capabilities(Capabilities::ALL, &mut sent);
    assert_eq!(sent, request.command);
    for_capabilities(granted, &mut sent);
    assert!(matches!(&sent, Command::AdmitTool { keys, .. } if keys.is_empty()));

    let report = include_bytes!("../fixtures/report-keys-command-v10.json");
    let report: Request = serde_json::from_slice(report).unwrap();
    assert!(fits_with(Capabilities::ALL, &report.command));
    assert!(!fits_with(granted, &report.command));
    for version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION {
        assert!(!fits_with(
            Capabilities::negotiate(version, None),
            &report.command
        ));
    }
    // Earlier admissions keep their bytes.
    let earlier = include_bytes!("../fixtures/admit-tool-command-v10.json");
    let request: Request = serde_json::from_slice(earlier).unwrap();
    assert_eq!(encode(&request).unwrap(), earlier);
}
