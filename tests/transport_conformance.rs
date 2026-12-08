//! The protocol 1 scenario vectors (`docs/protocol/vectors/`, issue #631)
//! sent over both transports (issues #628 and #653): each vector's requests
//! go to a coordinator of their own over the owner-only socket, and to
//! another over the loopback WebSocket. Every reply must meet the response
//! schema, and the two transports must answer each step alike. A live
//! coordinator reads the clock, so times are compared for presence, not
//! value; the reference core's exact replies are `protocol_conformance`'s.
//! Real sockets and real processes: the transports are what is verified.
#![cfg(unix)]

mod support;

#[path = "support/json_schema.rs"]
mod json_schema;
#[path = "support/transports.rs"]
mod transports;

use serde_json::Value;
use std::path::{Path, PathBuf};
use transports::{BOTH, Client, Coordinator, Transport, config_for};

fn protocol_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/protocol")
}

/// `value` with each time the coordinator read from its clock, and each
/// root it was given, replaced by a marker.
fn timeless(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                if name.ends_with("_ms") && field.is_u64() || name == "root" {
                    *field = Value::String(format!("<{name}>"));
                } else {
                    timeless(field);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(timeless),
        _ => {}
    }
}

/// Each step's reply to `vector`'s requests over `transport`.
fn replies(vector: &Value, transport: Transport) -> Vec<Value> {
    let coordinator = Coordinator::start(config_for(transport));
    let root = coordinator.base.join("checkout");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    // A socket connection carries one request, as a hook sends it; a
    // WebSocket connection carries them all.
    let mut client = Client::open(&coordinator, transport);
    let schemas = json_schema::Schemas::at(&protocol_dir().join("schema"));
    let mut replies = Vec::new();
    for step in vector["steps"].as_array().unwrap() {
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
            panic!("{transport:?}: {reply} does not meet the response schema: {why}");
        }
        timeless(&mut reply);
        replies.push(reply);
    }
    replies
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
fn every_scenario_vector_is_answered_alike_over_the_socket_and_the_websocket() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(protocol_dir().join("vectors"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 4, "the vectors are missing");
    for path in paths {
        let vector: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let [socket, web] = BOTH.map(|transport| replies(&vector, transport));
        let name = path.file_name().unwrap().to_string_lossy();
        assert_eq!(socket.len(), vector["steps"].as_array().unwrap().len());
        for (index, (socket, web)) in socket.iter().zip(&web).enumerate() {
            assert_eq!(socket, web, "{name} step {}", index + 1);
        }
    }
}
