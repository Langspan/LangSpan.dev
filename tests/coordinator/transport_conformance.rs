//! The protocol 1 scenario vectors (`docs/protocol/vectors/`, issue #631)
//! sent over the owner-only socket (issue #628), each vector's requests to a
//! coordinator of their own. Every reply must meet the response
//! schema and be the vector's reply, and the log must gain the vector's
//! events. A live coordinator reads the clock, so times are compared for
//! presence, not value.
//! Real sockets and real processes: the transport is what is verified.
#![cfg(unix)]

use crate::json_schema;
use crate::transports;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use transports::{Client, Coordinator, request};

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

/// Sends `vector`'s requests, and compares each reply and
/// the events the log gained with the vector's.
fn replay(name: &str, vector: &Value) {
    let coordinator = Coordinator::start(json!({}));
    let (boot, booted) = events_after(&coordinator, 0);
    assert_eq!(
        boot[0], vector["log"][0]["event"],
        "{name}: the first event"
    );
    let root = coordinator.base.join("checkout");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let schemas = json_schema::Schemas::at(&protocol_dir().join("schema"));
    let steps = vector["steps"].as_array().unwrap();
    let logged = |step: &Value| {
        let log = step["log"].as_array().unwrap();
        log.iter().map(|r| r["event"].clone()).collect::<Vec<_>>()
    };
    for (index, step) in steps.iter().enumerate() {
        let what = format!("{name} step {}", index + 1);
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
        let mut client = Client::open(&coordinator);
        client.send(&request);
        let mut reply = client.frame();
        if let Err(why) = schemas.check("response.schema.json", &reply) {
            panic!("{what}: {reply} does not meet the response schema: {why}");
        }
        assert_eq!(reply["replayed"], false, "{what}");
        assert_eq!(
            timeless(reply["outcome"].take()),
            timeless(step["reply"].clone()),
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
        "{name}: the log"
    );
}

fn checks_its_link(entry: &Value) -> &str {
    let digest = entry["digest"].as_str().unwrap();
    let (prev, stored) = (
        entry["prev_digest"].as_str().unwrap(),
        entry["stored"].as_str().unwrap(),
    );
    assert_eq!(
        langspan::store::chain::link(prev, stored),
        digest,
        "{entry}"
    );
    let event: Value = serde_json::from_str(stored).unwrap();
    assert_eq!(event, entry["event"], "{entry}");
    digest
}

#[test]
fn a_chained_page_links_each_event_to_the_one_before_it() {
    let coordinator = Coordinator::start(json!({}));
    coordinator.workspace("app", &["src/a.rs", "src/b.rs"]);
    coordinator.session("alice", "app");
    let first = coordinator.edit("e-1", "alice", "src/a.rs");
    coordinator.edit("e-2", "alice", "src/b.rs");
    let mut asked = request(
        "page",
        json!({"op":"events","after":first - 1,"limit":1000}),
    );
    let plain = coordinator.call(&asked);
    assert!(
        plain["outcome"]["events"][0].get("stored").is_none(),
        "{plain}"
    );
    asked["chained"] = true.into();
    let page = coordinator.call(&asked);
    let entries = page["outcome"]["events"].as_array().unwrap();
    assert!(entries.len() >= 4, "{page}");
    let mut head = checks_its_link(&entries[0]);
    for entry in &entries[1..] {
        assert_eq!(entry["prev_digest"], head, "{entry}");
        head = checks_its_link(entry);
    }
}

#[test]
fn every_scenario_vector_is_answered_and_logged_exactly() {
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
        replay(&name, &vector);
    }
}
