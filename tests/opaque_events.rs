//! Issue #413: a client reads an event type it does not know as an opaque
//! event, so a page keeps every event it was sent (ADR 0015). Pure
//! parsing and encoding of committed vectors: no daemon, socket or
//! repository.

use langspan::protocol::Response;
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
