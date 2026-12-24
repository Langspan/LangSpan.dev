use serde_json::{Value, json};
use std::collections::HashSet;

fn declared_values(schema: &Value) -> Vec<Value> {
    match schema["type"].as_str().unwrap() {
        "string" => {
            let values = schema["enum"].as_array().unwrap();
            assert!(values.iter().all(Value::is_string));
            assert_eq!(schema, &json!({"type":"string", "enum":values}));
            values.clone()
        }
        "integer" => {
            let fixed = schema["minimum"].as_u64().unwrap();
            assert_eq!(
                schema,
                &json!({"type":"integer", "minimum":fixed, "maximum":fixed})
            );
            vec![json!(fixed)]
        }
        "object" => {
            let properties = schema["properties"].as_object().unwrap();
            let mut shape = json!({"type":"object", "properties":properties});
            let mut required = Vec::new();
            if let Some(names) = schema.get("required") {
                required = serde_json::from_value::<Vec<String>>(names.clone()).unwrap();
                assert!(required.iter().all(|name| properties.contains_key(name)));
                shape["required"] = names.clone();
            }
            assert_eq!(schema, &shape);
            let mut objects = vec![json!({})];
            for (name, field) in properties {
                let values = declared_values(field);
                let mut next = Vec::new();
                for object in objects {
                    for value in &values {
                        let mut with_field = object.clone();
                        with_field[name] = value.clone();
                        next.push(with_field);
                    }
                    if !required.contains(name) {
                        next.push(object);
                    }
                }
                objects = next;
            }
            objects
        }
        kind => panic!("unsupported discovery field type {kind}"),
    }
}

#[test]
fn discovery_wire_type_matches_published_schema() {
    let schema: Value =
        serde_json::from_str(include_str!("../../../../spec/wcp/v0.1/schema.json")).unwrap();
    let expected: HashSet<_> = declared_values(&schema["$defs"]["discovery"])
        .into_iter()
        .collect();
    let available = [
        "langspan_admit",
        "langspan_complete",
        "langspan_handoff",
        "langspan_integrate_check",
        "langspan_events",
    ];
    let mut actual = HashSet::new();
    for mask in 0..(1 << available.len()) {
        let tools: Vec<_> = available
            .iter()
            .enumerate()
            .filter_map(|(i, &tool)| (mask & (1 << i) != 0).then_some(tool))
            .collect();
        for skills in [false, true] {
            for semantic in [false, true] {
                actual.insert(
                    serde_json::to_value(langspan_core::wcp_discovery(&tools, skills, semantic))
                        .unwrap(),
                );
            }
        }
    }
    assert_eq!(actual.len(), 64);
    assert_eq!(actual, expected);
}
