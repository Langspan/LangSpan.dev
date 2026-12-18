//! The protocol 1 specification (`docs/protocol/`) against the reference
//! coordinator (issue #631). Each scenario vector is replayed through the
//! wire decoder and the pure core, in the order the store applies them: the
//! leases expired at the request's time, then the decision. Every frame and
//! event in it must meet its JSON Schema. In-process, with no daemon: the
//! decisions are a pure function of the log, the command, the request ID and
//! the time (ADR 0043, "Determinism and replay").
//!
//! To change a vector's expected replies and log on purpose, run this test
//! with `LANGSPAN_UPDATE_GOLDEN=1` and review `git diff docs/protocol`.

mod support;

#[path = "support/json_schema.rs"]
mod json_schema;

use json_schema::Schemas;
use langspan::protocol::{
    CAPABILITIES, Capabilities, PROTOCOL_VERSION, Request, Response, answers, encode_for,
    encode_with,
};
use langspan_core::{Command, Event, RecordedEvent, State, apply, decide, expiry_events};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const UPDATE: &str = "LANGSPAN_UPDATE_GOLDEN";

fn protocol_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/protocol")
}

fn schemas() -> Schemas {
    Schemas::at(&protocol_dir().join("schema"))
}

fn read(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn meets(reference: &str, value: &Value, what: &str) {
    if let Err(why) = schemas().check(reference, value) {
        panic!("{what} does not meet {reference}: {why}");
    }
}

#[test]
fn intent_lease_schema_and_capability_agree_with_the_wire() {
    let mut response: Response =
        serde_json::from_str(include_str!("../fixtures/intent-outcome-v10.json")).unwrap();
    let old = Capabilities::negotiate(10, None);
    let langspan_core::Outcome::Intent { intent, .. } = &mut response.outcome else {
        panic!("expected intent fixture");
    };
    intent.expires_at_ms = Some(1500);
    for op in ["intent_set", "intent_plan"] {
        let mut wire = json!({"version":10,"request_id":"set","command":{
            "op":op,"session_id":"s","paths":["a.rs"],"summary":"edit"
        }});
        meets("request.schema.json", &wire, op);
        wire["command"]["ttl_ms"] = json!(1000);
        meets("request.schema.json", &wire, op);
        let request: Request = serde_json::from_value(wire.clone()).unwrap();
        assert!(langspan::protocol::fits_with(
            Capabilities::OWN,
            &request.command
        ));
        let contracts_only = Capabilities::negotiate(10, Some(&["intent_contracts".into()]));
        assert!(!langspan::protocol::fits_with(
            contracts_only,
            &request.command
        ));
        wire["command"]["ttl_ms"] = json!("1000");
        assert!(schemas().check("request.schema.json", &wire).is_err());
    }
    for (caps, expected) in [(old, None), (Capabilities::OWN, Some(1500))] {
        let line = encode_with(caps, None, &response).unwrap();
        let wire: Value = serde_json::from_slice(&line).unwrap();
        meets("response.schema.json", &wire, "intent response");
        meets(
            "event.schema.json",
            &json!({"type":"intent_set","intent":wire["outcome"]["intent"]}),
            "intent event",
        );
        assert_eq!(
            wire["outcome"]["intent"]["expires_at_ms"].as_u64(),
            expected
        );
    }
}

/// Fold `events` into `state` as entries of the log after `log`, checking
/// each against the event schema.
fn record(state: &mut State, log: &mut Vec<RecordedEvent>, events: Vec<Event>, what: &str) {
    for event in events {
        meets(
            "event.schema.json",
            &serde_json::to_value(&event).unwrap(),
            what,
        );
        apply(state, &event)
            .unwrap_or_else(|e| panic!("{what}: the core refused its own event: {e}"));
        let seq = log.len() as u64 + 1;
        log.push(RecordedEvent { seq, event });
    }
}

/// Replays one vector; returns it with the replies and log the core gives.
fn replay(name: &str, vector: &Value) -> Value {
    let mut state = State::default();
    let mut log = Vec::new();
    let start: Vec<RecordedEvent> = serde_json::from_value(vector["log"].clone())
        .unwrap_or_else(|e| panic!("{name}: its starting log does not read: {e}"));
    for (index, recorded) in start.into_iter().enumerate() {
        assert_eq!(
            recorded.seq,
            index as u64 + 1,
            "{name}: the starting log skips a seq"
        );
        record(&mut state, &mut log, vec![recorded.event], name);
    }
    let mut actual = vector.clone();
    for (index, step) in vector["steps"].as_array().unwrap().iter().enumerate() {
        let what = format!("{name} step {}", index + 1);
        meets("request.schema.json", &step["request"], &what);
        let request: Request = serde_json::from_value(step["request"].clone())
            .unwrap_or_else(|e| panic!("{what}: the wire decoder refuses the request: {e}"));
        assert!(
            answers(request.version),
            "{what}: version {}",
            request.version
        );
        let now_ms = step["now_ms"]
            .as_u64()
            .unwrap_or_else(|| panic!("{what}: no now_ms"));
        let before = log.len();
        let expired = expiry_events(&state, now_ms);
        record(&mut state, &mut log, expired, &what);
        let decision = decide(&state, &request.command, &request.request_id, now_ms);
        record(&mut state, &mut log, decision.events, &what);
        let reply = serde_json::to_value(&decision.outcome).unwrap();
        meets("response.schema.json#/$defs/outcome", &reply, &what);
        if step.get("frame").is_some() {
            actual["steps"][index]["frame"] = frame(&request, &decision.outcome, &what);
        }
        actual["steps"][index]["reply"] = reply;
        actual["steps"][index]["log"] = serde_json::to_value(&log[before..]).unwrap();
    }
    actual
}

/// The response frame's `outcome`, and its `capabilities` when it carries
/// them, as the reference encodes `outcome` for `request`'s version and the
/// capabilities it names (ADR 0037): the shape that client is sent.
fn frame(request: &Request, outcome: &langspan_core::Outcome, what: &str) -> Value {
    let named = request.capabilities.as_deref();
    let response = Response {
        version: request.version,
        request_id: request.request_id.clone(),
        replayed: false,
        generation: 1,
        lease_valid: None,
        outcome: outcome.clone(),
    };
    let granted = Capabilities::negotiate(request.version, named);
    let wire: Value =
        serde_json::from_slice(&encode_with(granted, named, &response).unwrap()).unwrap();
    meets("response.schema.json", &wire, what);
    let mut frame = json!({"outcome": wire["outcome"]});
    if let Some(capabilities) = wire.get("capabilities") {
        frame["capabilities"] = capabilities.clone();
    }
    frame
}

#[test]
fn every_scenario_vector_replays_against_the_reference_core() {
    let dir = protocol_dir().join("vectors");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    names.sort();
    assert!(
        names.len() >= 4,
        "the vectors are missing from {}",
        dir.display()
    );
    let spec = std::fs::read_to_string(protocol_dir().join("README.md")).unwrap();
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            spec.contains(&format!("vectors/{name}")),
            "the spec does not list {name}"
        );
        let vector = read(&path);
        meets("vector.schema.json", &vector, &name);
        let actual = replay(&name, &vector);
        if std::env::var_os(UPDATE).is_some() {
            if actual == vector {
                continue;
            }
            let text = serde_json::to_string_pretty(&actual).unwrap() + "\n";
            std::fs::write(&path, text).unwrap();
            continue;
        }
        for (index, (want, got)) in vector["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(actual["steps"].as_array().unwrap())
            .enumerate()
        {
            for part in ["reply", "frame", "log"] {
                assert_eq!(
                    want[part],
                    got[part],
                    "{name} step {}: the {part} differs from the vector; if the change is intended, run with {UPDATE}=1 and review `git diff docs/protocol`",
                    index + 1
                );
            }
        }
    }
}

/// The golden frames of the commands, outcomes and events protocol 1
/// covers meet its schema: the same shapes the daemon's own tests pin.
#[test]
fn the_golden_fixtures_of_protocol_1_frames_meet_the_schema() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let cases = [
        ("request.schema.json", "command", &PROTOCOL_1_COMMANDS[..]),
        ("response.schema.json", "outcome", &PROTOCOL_1_OUTCOMES[..]),
        ("event.schema.json", "event", &PROTOCOL_1_EVENTS[..]),
    ];
    for (schema, kind, names) in cases {
        for name in names {
            let file = format!("{name}-{kind}-v10.json");
            let mut value = read(&fixtures.join(&file));
            if kind == "event" {
                value = json!({"seq": 1, "event": value});
            }
            meets(schema, &value, &file);
        }
    }
    let frames = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/frames");
    for name in DAEMON_ERROR_FRAMES {
        let file = format!("{name}.json");
        meets("response.schema.json", &read(&frames.join(&file)), &file);
    }
}

/// The first event page a newly started reference coordinator gives a
/// version-10 client that names no capabilities meets the schema: it holds
/// `booted` and `clock_anchored`. A real store file, because what opening
/// one logs is what this verifies.
#[test]
fn a_new_coordinators_first_event_page_meets_the_schema() {
    let dir = support::scratch_dir("ls-first-page");
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = langspan::store::Store::open(&dir.join("state.sqlite3")).unwrap();
    let command = Command::Events {
        after: 0,
        limit: 100,
    };
    let execution = store.execute("page-1", &command, &command, 1).unwrap();
    let response = Response {
        version: 10,
        request_id: "page-1".into(),
        replayed: execution.replayed,
        generation: execution.generation,
        lease_valid: execution.lease_valid,
        outcome: execution.outcome,
    };
    let wire: Value = serde_json::from_slice(&encode_for(10, &response).unwrap()).unwrap();
    let types: Vec<&Value> = wire["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|recorded| &recorded["event"]["type"])
        .collect();
    assert_eq!(types, [&json!("booted"), &json!("clock_anchored")]);
    meets("response.schema.json", &wire, "the first event page");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An event page MAY carry a type outside protocol 1 (an extension event),
/// which the schema admits by its `type` alone; a protocol 1 type still
/// has to meet its own shape.
#[test]
fn an_event_page_admits_extension_events_and_checks_protocol_1_ones() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let extension = read(&fixtures.join("session-seen-event-v10.json"));
    meets(
        "event.schema.json",
        &json!({"seq": 3, "event": extension}),
        "session-seen-event-v10.json",
    );
    for event in [
        json!({"type": "booted", "generation": 1, "extra": true}),
        json!({"type": "clock_anchored", "anchor": {"generation": 1}}),
        json!({"generation": 1}),
    ] {
        assert!(
            schemas()
                .check("event.schema.json#/$defs/event", &event)
                .is_err(),
            "{event} met the event schema"
        );
    }
}

const DAEMON_ERROR_FRAMES: [&str; 7] = [
    "unsupported-newer",
    "unsupported-older",
    "request-not-json",
    "request-not-read",
    "request-over-64-kib",
    "request-without-newline",
    "read-timeout",
];

const PROTOCOL_1_COMMANDS: [&str; 10] = [
    "workspace-register",
    "session-register",
    "observe-session-liveness",
    "admit",
    "admit-tool",
    "observe-source",
    "report-keys",
    "observe-tool",
    "complete",
    "events",
];
const PROTOCOL_1_OUTCOMES: [&str; 11] = [
    "workspace",
    "session",
    "session-liveness",
    "admitted",
    "conflict",
    "stale-base",
    "source-observed",
    "keys-reported",
    "observed",
    "completed",
    "events",
];
const PROTOCOL_1_EVENTS: [&str; 13] = [
    "booted",
    "conflict-table-loaded",
    "clock-anchored",
    "workspace-registered",
    "session-registered",
    "session-liveness-observed",
    "lease-granted",
    "lease-completed",
    "lease-expired",
    "source-observed",
    "keys-recorded",
    "operation-observed",
    "write-refused",
];

/// The capabilities the spec marks as not built. When a slice adds one,
/// this fails until the spec describes it as built, with its vectors.
const NOT_BUILT: [&str; 0] = [];

#[test]
fn the_spec_marks_as_not_built_only_what_the_coordinator_lacks() {
    let spec = std::fs::read_to_string(protocol_dir().join("README.md")).unwrap();
    for name in NOT_BUILT {
        assert!(
            !CAPABILITIES.iter().any(|(known, _)| *known == name),
            "the coordinator now has {name}: describe it as built in docs/protocol/README.md, add its schema and vectors, and remove it from NOT_BUILT"
        );
        assert!(
            spec.contains(&format!("| `{name}` | Not built |")),
            "docs/protocol/README.md does not mark {name} as not built"
        );
    }
}

/// The capabilities a table names in its first column, between the
/// headings `from` and `to` of `text`.
fn table_names<'a>(text: &'a str, from: &str, to: &str) -> Vec<&'a str> {
    let start = text.find(from).unwrap_or_else(|| panic!("no {from}"));
    let end = start + text[start..].find(to).unwrap_or_else(|| panic!("no {to}"));
    let mut names: Vec<&str> = text[start..end]
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split_once("` |"))
        .map(|(name, _)| name)
        .collect();
    names.sort_unstable();
    names
}

/// Protocol 1 is wire version 10 with the four capabilities of ADR 0043's
/// "Versioning" table: the spec's status table names the same four, and
/// each one the reference knows has no "since" version, so a client of
/// versions 3 to 10 that names none never gets it (issue #639).
#[test]
fn protocol_1_is_wire_10_with_the_four_capabilities_named_alike_everywhere() {
    let adr = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr/0043-coordination-protocol.md");
    let adr = std::fs::read_to_string(adr).unwrap();
    let spec = std::fs::read_to_string(protocol_dir().join("README.md")).unwrap();
    let protocol_1 = table_names(&adr, "### Versioning", "### Clients");
    assert_eq!(
        protocol_1,
        [
            "chained_events",
            "composition_table",
            "subscriptions",
            "versioned_keys"
        ]
    );
    assert_eq!(table_names(&spec, "## Status", "## Scope"), protocol_1);
    for (name, since) in CAPABILITIES {
        if protocol_1.contains(name) {
            assert_eq!(*since, None, "{name} reaches a client that did not name it");
        }
    }
    let named: Vec<String> = protocol_1.iter().map(|name| (*name).to_string()).collect();
    let granted = Capabilities::negotiate(PROTOCOL_VERSION, Some(&named)).names();
    let known: Vec<&str> = CAPABILITIES.iter().map(|(name, _)| *name).collect();
    let expected: Vec<&str> = protocol_1
        .into_iter()
        .filter(|name| known.contains(name))
        .collect();
    assert_eq!(
        granted, expected,
        "a protocol 1 client is granted what the reference knows"
    );
}

/// The checker fails closed: an extra field, a missing one, a wrong type,
/// a bound and a keyword it does not implement each fail.
#[test]
fn the_schema_checker_refuses_what_the_schema_does_not_allow() {
    let dir = support::scratch_dir("ls-schema");
    std::fs::create_dir_all(&dir).unwrap();
    let schema = json!({
        "type": "object",
        "required": ["id"],
        "additionalProperties": false,
        "properties": {
            "id": {"type": "string", "maxLength": 3},
            "n": {"$ref": "#/$defs/n"},
            "at": {"type": "number", "minimum": 0},
            "kind": {"type": "string", "not": {"enum": ["taken"]}}
        },
        "$defs": {"n": {"oneOf": [{"const": 1}, {"const": 2}]}}
    });
    std::fs::write(dir.join("t.json"), schema.to_string()).unwrap();
    std::fs::write(dir.join("u.json"), r#"{"pattern":"x"}"#).unwrap();
    let schemas = Schemas::at(&dir);
    assert_eq!(
        schemas.check("t.json", &json!({"id": "abc", "n": 2, "kind": "free"})),
        Ok(())
    );
    for (value, why) in [
        (json!({"id": "abc", "extra": 1}), "$.extra: not allowed"),
        (json!({"n": 1}), "missing required id"),
        (json!({"id": 7}), "expected [\"string\"]"),
        (json!({"id": "a", "at": -1}), "value -1 is below 0"),
        (json!({"id": "a", "at": -0.5}), "value -0.5 is below 0"),
        (json!({"id": "abcd"}), "length 4 is above 3"),
        (json!({"id": "a", "n": 3}), "matches no branch of oneOf"),
        (
            json!({"id": "a", "kind": "taken"}),
            "matches the schema `not` excludes",
        ),
    ] {
        let error = schemas.check("t.json", &value).unwrap_err();
        assert!(error.contains(why), "{value}: {error}");
    }
    let error = schemas.check("u.json", &json!("x")).unwrap_err();
    assert!(error.contains("outside the checked subset"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}
