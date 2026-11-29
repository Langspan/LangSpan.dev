//! The `worked_examples` capability on the wire (roadmap C11, issue #48): a
//! client without it, and every client of an earlier version, is sent no
//! `example_recorded`, `example_shown` or `example_retired` event; its page
//! counts each as withheld. Encoding only; no daemon runs.
use langspan::protocol::{
    Capabilities, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Response, encode_for, encode_with,
};
use langspan_core::{Outcome, RecordedEvent};

const EVENTS: [(&str, &str); 3] = [
    (
        "example_recorded",
        include_str!("../fixtures/example-recorded-event-v10.json"),
    ),
    (
        "example_shown",
        include_str!("../fixtures/example-shown-event-v10.json"),
    ),
    (
        "example_retired",
        include_str!("../fixtures/example-retired-event-v10.json"),
    ),
];

fn page(event: &str) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id: "r-1".into(),
        replayed: false,
        generation: 4,
        lease_valid: None,
        outcome: Outcome::Events {
            events: vec![RecordedEvent {
                seq: 1,
                event: serde_json::from_str(event).unwrap(),
            }],
        },
    }
}

#[test]
fn worked_example_events_reach_only_a_client_with_worked_examples() {
    let others: Vec<String> = Capabilities::ALL
        .names()
        .into_iter()
        .filter(|name| name != "worked_examples" && name != "opaque_events")
        .collect();
    let without = Capabilities::negotiate(PROTOCOL_VERSION, Some(&others));
    let all = Capabilities::ALL.names();
    for (name, event) in EVENTS {
        let response = page(event);
        let text =
            String::from_utf8(encode_with(without, Some(&others), &response).unwrap()).unwrap();
        assert!(!text.contains(name), "{text}");
        assert!(text.contains("\"withheld\":1"), "{text}");
        let text =
            String::from_utf8(encode_with(Capabilities::ALL, Some(&all), &response).unwrap())
                .unwrap();
        assert!(text.contains(name), "{text}");
        for version in OLDEST_PROTOCOL_VERSION..PROTOCOL_VERSION {
            let text = String::from_utf8(encode_for(version, &response).unwrap()).unwrap();
            assert!(!text.contains(name), "version {version}: {text}");
        }
    }
}
