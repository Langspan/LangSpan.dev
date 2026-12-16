#[path = "support/json_schema.rs"]
mod json_schema;

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn spec_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/wcp/v0.1")
}

fn read_json(name: &str) -> Value {
    let path = spec_dir().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn error_codes(schema: &Value, failure: &str) -> Vec<(i64, String)> {
    schema["$defs"][failure]["properties"]["error"]["oneOf"]
        .as_array()
        .unwrap_or_else(|| panic!("{failure} lists no error branches"))
        .iter()
        .map(|branch| {
            let code = &branch["properties"]["code"];
            assert_eq!(code["minimum"], code["maximum"], "{branch}");
            let message = branch["properties"]["message"]["const"].as_str().unwrap();
            (code["minimum"].as_i64().unwrap(), message.to_string())
        })
        .collect()
}

#[test]
fn messaging_examples_meet_or_break_the_published_schemas() {
    let schemas = json_schema::Schemas::at(&spec_dir());
    let cases = read_json("examples/messages.json");
    let mut met = BTreeSet::new();
    for (verdict, must_meet) in [("valid", true), ("invalid", false)] {
        let list = cases[verdict]
            .as_array()
            .unwrap_or_else(|| panic!("no {verdict} list"));
        assert!(!list.is_empty(), "no {verdict} examples");
        for case in list {
            let reference = case["schema"].as_str().unwrap();
            let outcome = schemas.check(reference, &case["value"]);
            assert_eq!(
                outcome.is_ok(),
                must_meet,
                "{verdict} example for {reference}: {}\n{outcome:?}",
                case["value"]
            );
            if must_meet {
                met.insert(reference.to_string());
            }
        }
    }
    for reference in [
        "schema.json#/$defs/discovery",
        "messages.schema.json#/$defs/discovery",
        "messages.schema.json#/$defs/registerRequest",
        "messages.schema.json#/$defs/sendRequest",
        "messages.schema.json#/$defs/sendSuccess",
        "messages.schema.json#/$defs/delivery",
        "messages.schema.json#/$defs/failure",
    ] {
        assert!(
            met.contains(reference),
            "no valid example meets {reference}"
        );
    }
}

#[test]
fn the_messaging_schema_file_accepts_frames_and_refuses_anything_else() {
    let schemas = json_schema::Schemas::at(&spec_dir());
    let cases = read_json("examples/messages.json");
    let frames: Vec<&Value> = cases["valid"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| &case["value"])
        .filter(|value| value.get("jsonrpc").is_some())
        .collect();
    assert!(
        frames.len() >= 6,
        "too few frame examples: {}",
        frames.len()
    );
    for frame in frames {
        let outcome = schemas.check("messages.schema.json", frame);
        assert!(outcome.is_ok(), "{frame}\n{outcome:?}");
    }
    for malformed in [
        json!(false),
        json!({}),
        json!({"jsonrpc":"2.0","id":1,"method":"messages/send"}),
        json!({"jsonrpc":"2.0","id":1,"method":"messages/ack","params":{"session_id":"w"}}),
        json!({"jsonrpc":"2.0","id":1,"result":{"structured":{},"summary":"s","door":"two-way"}}),
    ] {
        assert!(
            schemas.check("messages.schema.json", &malformed).is_err(),
            "the schema file accepts {malformed}"
        );
    }
}

#[derive(Default)]
struct Run {
    injected: usize,
    replies: usize,
    exited: bool,
    retried: bool,
}

fn run_scenario(schemas: &json_schema::Schemas, name: &str, steps: &[Value]) -> Run {
    let mut run = Run::default();
    let (mut acked, mut sent, mut first_error) = (false, None, None);
    for step in steps {
        let frame = &step["frame"];
        let kind = step["step"].as_str().unwrap();
        let reference = match kind {
            "inject" => "messages.schema.json#/$defs/delivery",
            "exit" => "",
            _ => "messages.schema.json",
        };
        if !reference.is_empty() {
            let outcome = schemas.check(reference, frame);
            assert!(outcome.is_ok(), "{name}: {kind} {frame}\n{outcome:?}");
        }
        match kind {
            "send" | "retry" => {
                run.retried |= kind == "retry";
                let params = &frame["params"];
                assert_eq!(*sent.get_or_insert(params), params, "{name}: retry differs");
            }
            "inject" => run.injected += 1,
            "ack" => acked = !run.exited,
            "exit" => run.exited = true,
            "reply" => {
                run.replies += 1;
                if frame.get("result").is_some() {
                    assert!(acked, "{name}: success before an acknowledgement");
                    continue;
                }
                let error = &frame["error"];
                assert_eq!(error["message"], "MESSAGE_UNDELIVERED", "{name}");
                let structured = &error["data"]["structured"];
                assert!(!acked, "{name}: undelivered after an acknowledgement");
                assert_eq!(structured["injected"], run.injected > 0, "{name}");
                if run.exited {
                    assert_eq!(structured["reason"], "recipient_exited", "{name}");
                }
                let first = first_error.get_or_insert(structured);
                assert_eq!(*first, structured, "{name}: a retry saw another outcome");
            }
            other => panic!("{name}: unknown step {other}"),
        }
    }
    run
}

#[test]
fn exit_scenarios_report_undelivered_and_never_inject_twice() {
    let schemas = json_schema::Schemas::at(&spec_dir());
    let cases = read_json("examples/messages.json");
    let runs: BTreeMap<String, Run> = cases["scenarios"]
        .as_array()
        .expect("examples/messages.json lists no scenarios")
        .iter()
        .map(|scenario| {
            let name = scenario["name"].as_str().unwrap();
            let steps = scenario["steps"].as_array().unwrap();
            (name.to_string(), run_scenario(&schemas, name, steps))
        })
        .collect();
    for (name, injections, exits) in [
        ("acknowledged", 1, false),
        ("exit before injection", 0, true),
        ("exit after injection before acknowledgement", 1, true),
    ] {
        let run = runs
            .get(name)
            .unwrap_or_else(|| panic!("no scenario {name}"));
        assert_eq!(run.injected, injections, "{name}: injection count");
        assert_eq!(run.exited, exits, "{name}");
        if exits {
            assert!(
                run.retried && run.replies == 2,
                "{name}: needs a retried send"
            );
        }
    }
}

#[test]
fn messaging_errors_are_new_standard_errors_listed_in_the_spec() {
    let spec = std::fs::read_to_string(spec_dir().join("spec.md")).unwrap();
    let core = error_codes(&read_json("schema.json"), "failure");
    let messaging = error_codes(&read_json("messages.schema.json"), "failure");
    let names: BTreeSet<_> = messaging.iter().map(|(_, name)| name.as_str()).collect();
    for name in ["ROLE_FORBIDDEN", "MESSAGE_UNDELIVERED"] {
        assert!(names.contains(name), "messages.schema.json lacks {name}");
    }
    let codes: BTreeSet<_> = messaging.iter().map(|(code, _)| *code).collect();
    assert_eq!(codes.len(), messaging.len(), "duplicate messaging codes");
    for (code, name) in &messaging {
        assert!(
            core.iter()
                .all(|(taken, other)| taken != code && other != name),
            "{code} {name} collides with a core error"
        );
        assert!(
            spec.contains(&format!("| {code} | {name} |")),
            "spec.md error table lacks {code} {name}"
        );
    }
}
