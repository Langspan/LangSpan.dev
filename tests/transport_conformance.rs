//! The protocol 1 scenario vectors (`docs/protocol/vectors/`, issue #631)
//! sent over both transports (issues #628 and #653): each vector's requests
//! go to a coordinator of their own over the owner-only socket, and to
//! another over the loopback WebSocket. Every reply must meet the response
//! schema and be the vector's reply, and the log must gain the vector's
//! events. A live coordinator reads the clock, so times are compared for
//! presence, not value.
//! Real sockets and real processes: the transports are what is verified.
#![cfg(unix)]

mod support;

#[path = "support/json_schema.rs"]
mod json_schema;
#[path = "support/transports.rs"]
mod transports;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use transports::{BOTH, Client, Coordinator, Transport, config_for, request};

fn protocol_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/protocol")
}

/// `value` with each time, root and observed liveness replaced by a marker.
/// A live coordinator has a wall clock and the vectors have none, so the wall
/// time of a session's last contact is left out.
fn timeless(mut value: Value) -> Value {
    fn mask(value: &mut Value, within: &str) {
        match value {
            Value::Object(fields) => {
                fields.retain(|name, field| name != "last_contact_wall_ms" || !field.is_u64());
                for (name, field) in fields.iter_mut() {
                    let time = name.starts_with("ms_") || name.ends_with("_ms");
                    if time && field.is_u64()
                        || name == "root"
                        || within == "liveness" && name == "status"
                    {
                        *field = format!("<{name}>").into();
                    } else {
                        mask(field, name);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| mask(item, within)),
            _ => {}
        }
    }
    mask(&mut value, "");
    value
}

/// The log's events after `after`, and the seq of the last.
fn events_after(coordinator: &Coordinator, after: u64) -> (Vec<Value>, u64) {
    let page = coordinator.call(&request(
        &format!("events-{after}"),
        json!({"op":"events","after":after,"limit":1000}),
    ));
    let recorded = page["outcome"]["events"].as_array().unwrap();
    let last = recorded
        .last()
        .map_or(after, |r| r["seq"].as_u64().unwrap());
    (recorded.iter().map(|r| r["event"].clone()).collect(), last)
}

/// Sends `vector`'s requests over `transport`, and compares each reply and
/// the events the log gained with the vector's. How far the index is decides
/// a conflict's `semantic_status`, so only its presence is compared.
fn replay(name: &str, vector: &Value, transport: Transport) {
    let coordinator = Coordinator::start(config_for(transport));
    let (boot, booted) = events_after(&coordinator, 0);
    assert_eq!(
        boot[0], vector["log"][0]["event"],
        "{name}: the first event"
    );
    let root = coordinator.base.join("checkout");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let mut client = Client::open(&coordinator, transport);
    let schemas = json_schema::Schemas::at(&protocol_dir().join("schema"));
    let steps = vector["steps"].as_array().unwrap();
    let logged = |step: &Value| {
        let log = step["log"].as_array().unwrap();
        log.iter().map(|r| r["event"].clone()).collect::<Vec<_>>()
    };
    for (index, step) in steps.iter().enumerate() {
        let what = format!("{name} step {} over {transport:?}", index + 1);
        if logged(step)
            .iter()
            .any(|event| event["type"] == "lease_expired")
        {
            coordinator.set_clock_ahead(step["now_ms"].as_u64().unwrap());
        }
        let mut request = step["request"].clone();
        if request["command"]["root"].is_string() {
            request["command"]["root"] = root.to_string_lossy().into_owned().into();
        }
        if matches!(transport, Transport::Socket) {
            client = Client::open(&coordinator, transport);
        }
        client.send(&request);
        let mut reply = client.frame();
        if let Err(why) = schemas.check("response.schema.json", &reply) {
            panic!("{what}: {reply} does not meet the response schema: {why}");
        }
        assert_eq!(reply["replayed"], false, "{what}");
        let mut expected = step["reply"].clone();
        if expected["type"] == "conflict" {
            expected["semantic_status"] = reply["outcome"]["semantic_status"].clone();
        }
        assert_eq!(
            timeless(reply["outcome"].take()),
            timeless(expected),
            "{what}"
        );
    }
    let (mut gained, _) = events_after(&coordinator, booted);
    gained.retain(|event| {
        schemas
            .check("event.schema.json#/$defs/extension", event)
            .is_err()
    });
    let expected: Vec<Value> = steps.iter().flat_map(logged).collect();
    assert_eq!(
        timeless(gained.into()),
        timeless(expected.into()),
        "{name}: the log over {transport:?}"
    );
}

/// The golden subscription frames meet their schema. In-process: these are
/// files, read without a coordinator.
#[test]
fn the_golden_subscription_frames_meet_the_schema() {
    let schemas = json_schema::Schemas::at(&protocol_dir().join("schema"));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    for (file, reference) in [
        (
            "subscribe-frame-v10.json",
            "subscription.schema.json#/$defs/request",
        ),
        ("subscribed-frame-v10.json", "subscription.schema.json"),
        ("event-frame-v10.json", "subscription.schema.json"),
        ("intent-event-frame-v10.json", "subscription.schema.json"),
        ("resync-frame-v10.json", "subscription.schema.json"),
    ] {
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(fixtures.join(file)).unwrap()).unwrap();
        if let Err(why) = schemas.check(reference, &value) {
            panic!("{file} does not meet {reference}: {why}");
        }
    }
}

#[test]
fn every_scenario_vector_is_answered_and_logged_exactly_over_both_transports() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(protocol_dir().join("vectors"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 4, "the vectors are missing");
    for path in paths {
        let vector: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        for transport in BOTH {
            replay(&name, &vector, transport);
        }
    }
}
