#[path = "support/json_schema.rs"]
mod json_schema;

use serde_json::Value;
use std::collections::BTreeSet;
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
fn messaging_errors_are_new_standard_errors_listed_in_the_spec() {
    let spec = std::fs::read_to_string(spec_dir().join("spec.md")).unwrap();
    let core = error_codes(&read_json("schema.json"), "failure");
    let messaging = error_codes(&read_json("messages.schema.json"), "failure");
    let names: BTreeSet<_> = messaging.iter().map(|(_, name)| name.as_str()).collect();
    for name in ["ROLE_FORBIDDEN", "RECIPIENT_EXITED", "DELIVERY_TIMEOUT"] {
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
