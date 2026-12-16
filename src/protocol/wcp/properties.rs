use super::format::{OWNER_ONLY_SUMMARY, coordinator_lost, encode_line, parse_error, unavailable};
use super::plan::{Action, Planned, Shape, plan_bytes, planned_reply_ids};
use crate::protocol::read_frame;
use langspan_core::wcp::{ErrorKind, Frame, failure, success};
use langspan_core::wcp_discovery;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

const KNOWN_METHODS: [&str; 16] = [
    "wcp/initialize",
    "notifications/initialized",
    "sessions/register",
    "sessions/list",
    "sessions/show",
    "sessions/end",
    "leases/acquire",
    "leases/release",
    "leases/list",
    "handoffs/create",
    "handoffs/list",
    "gates/verify",
    "gates/status",
    "state/snapshot",
    "notifications/poll",
    "notifications/subscribe",
];

fn schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(include_str!("../../../spec/wcp/v0.1/schema.json")).unwrap()
    })
}

fn is_valid_id(value: &Value) -> bool {
    matches!(value, Value::Null | Value::String(_) | Value::Number(_))
}

fn round_trip_reply(reply: &Value) -> Result<(), TestCaseError> {
    let wire = encode_line(reply);
    let frame = read_frame(wire.as_slice())
        .map_err(|e| TestCaseError::fail(format!("read_frame failed: {e}")))?;
    let back: Value = serde_json::from_slice(&frame)
        .map_err(|e| TestCaseError::fail(format!("decode reply failed: {e}")))?;
    prop_assert_eq!(&back, reply);
    Ok(())
}

fn assert_data_matches_schema(data: &Value, data_schema: &Value) -> Result<(), TestCaseError> {
    let obj = data
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("error.data is not an object: {data}")))?;
    for req in data_schema["required"].as_array().unwrap() {
        let key = req.as_str().unwrap();
        prop_assert!(obj.contains_key(key), "error.data missing {key}: {data}");
    }
    let door_allowed = data_schema["properties"]["door"]["enum"]
        .as_array()
        .unwrap();
    prop_assert!(
        door_allowed.contains(&data["door"]),
        "door {:?} not in {door_allowed:?}",
        data["door"]
    );
    let summary = data["summary"]
        .as_str()
        .ok_or_else(|| TestCaseError::fail(format!("summary is not a string: {data}")))?;
    let min_len = data_schema["properties"]["summary"]["minLength"]
        .as_u64()
        .unwrap() as usize;
    let max_len = data_schema["properties"]["summary"]["maxLength"]
        .as_u64()
        .unwrap() as usize;
    prop_assert!(
        summary.len() >= min_len && summary.len() <= max_len,
        "summary len {} outside {min_len}..={max_len}",
        summary.len()
    );
    let structured_schema = &data_schema["properties"]["structured"];
    let structured = data["structured"]
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("structured is not an object: {data}")))?;
    if structured_schema
        .get("maxProperties")
        .and_then(Value::as_u64)
        == Some(0)
    {
        prop_assert!(
            structured.is_empty(),
            "structured must be empty: {structured:?}"
        );
    }
    if let Some(required) = structured_schema.get("required").and_then(Value::as_array) {
        for req in required {
            let key = req.as_str().unwrap();
            let val = structured
                .get(key)
                .ok_or_else(|| TestCaseError::fail(format!("structured missing {key}: {data}")))?;
            if let Some(allowed) = structured_schema["properties"][key]
                .get("enum")
                .and_then(Value::as_array)
            {
                prop_assert!(allowed.contains(val), "{key}={val} not in {allowed:?}");
            }
        }
    }
    Ok(())
}

fn assert_matches_failure(
    reply: &Value,
    expected_code: Option<i64>,
    expected_id: Option<&Value>,
) -> Result<(), TestCaseError> {
    let defs = &schema()["$defs"];
    let obj = reply
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("failure reply not object: {reply}")))?;
    prop_assert_eq!(obj.get("jsonrpc"), Some(&json!("2.0")));
    prop_assert!(
        !obj.contains_key("result"),
        "failure must omit result: {reply}"
    );
    let id = obj
        .get("id")
        .ok_or_else(|| TestCaseError::fail(format!("failure missing id: {reply}")))?;
    prop_assert!(is_valid_id(id), "invalid failure id: {id}");
    if let Some(expected) = expected_id {
        prop_assert_eq!(id, expected);
    }
    let error = obj
        .get("error")
        .and_then(Value::as_object)
        .ok_or_else(|| TestCaseError::fail(format!("failure missing error object: {reply}")))?;
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .ok_or_else(|| TestCaseError::fail(format!("error.code not integer: {reply}")))?;
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(|| TestCaseError::fail(format!("error.message not string: {reply}")))?;
    if let Some(want) = expected_code {
        prop_assert_eq!(code, want, "wrong error code in {}", reply);
    }
    let variants = defs["failure"]["properties"]["error"]["oneOf"]
        .as_array()
        .unwrap();
    let matched = variants.iter().find(|variant| {
        variant["properties"]["code"]["minimum"].as_i64() == Some(code)
            && variant["properties"]["code"]["maximum"].as_i64() == Some(code)
            && variant["properties"]["message"]["const"].as_str() == Some(message)
    });
    let variant = matched.ok_or_else(|| {
        TestCaseError::fail(format!(
            "error ({code}, {message:?}) not declared in schema: {reply}"
        ))
    })?;
    let data = error
        .get("data")
        .ok_or_else(|| TestCaseError::fail(format!("error missing data: {reply}")))?;
    assert_data_matches_schema(data, &variant["properties"]["data"])?;
    round_trip_reply(reply)?;
    Ok(())
}

fn assert_matches_request(frame: &Value) -> Result<(), TestCaseError> {
    let req_schema = &schema()["$defs"]["request"];
    let obj = frame
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("request not object: {frame}")))?;
    for req in req_schema["required"].as_array().unwrap() {
        let key = req.as_str().unwrap();
        prop_assert!(obj.contains_key(key), "request missing {key}: {frame}");
    }
    prop_assert_eq!(obj.get("jsonrpc"), Some(&json!("2.0")));
    prop_assert!(is_valid_id(&obj["id"]));
    prop_assert_eq!(obj.get("method"), Some(&json!("wcp/initialize")));
    prop_assert!(
        obj["params"]
            .as_object()
            .and_then(|p| p.get("protocolVersion"))
            .is_some_and(Value::is_string),
        "request params.protocolVersion must be string: {frame}"
    );
    Ok(())
}

fn assert_matches_notification(frame: &Value) -> Result<(), TestCaseError> {
    let obj = frame
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("notification not object: {frame}")))?;
    prop_assert!(
        !obj.contains_key("id"),
        "notification must omit id: {frame}"
    );
    prop_assert_eq!(obj.get("jsonrpc"), Some(&json!("2.0")));
    prop_assert!(obj.get("method").is_some_and(Value::is_string));
    Ok(())
}

fn assert_matches_success(reply: &Value, expected_id: &Value) -> Result<(), TestCaseError> {
    let obj = reply
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("success not object: {reply}")))?;
    prop_assert_eq!(obj.get("jsonrpc"), Some(&json!("2.0")));
    prop_assert_eq!(obj.get("id"), Some(expected_id));
    prop_assert!(!obj.contains_key("error"));
    let result = obj
        .get("result")
        .ok_or_else(|| TestCaseError::fail(format!("success missing result: {reply}")))?;
    prop_assert_eq!(result.get("door"), Some(&json!("two-way")));
    let summary = result["summary"]
        .as_str()
        .ok_or_else(|| TestCaseError::fail(format!("summary not string: {reply}")))?;
    prop_assert!(!summary.is_empty() && summary.len() <= 512);
    let discovery = &result["structured"];
    prop_assert_eq!(discovery.get("protocolVersion"), Some(&json!("0.1")));
    let caps = discovery["capabilities"]
        .as_object()
        .ok_or_else(|| TestCaseError::fail(format!("capabilities not object: {reply}")))?;
    for key in [
        "leases",
        "handoffs",
        "gates",
        "events",
        "skills",
        "conflicts",
    ] {
        prop_assert!(
            caps.contains_key(key),
            "capabilities missing {key}: {reply}"
        );
    }
    round_trip_reply(reply)?;
    Ok(())
}

fn rpc_id() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        "[A-Za-z0-9._-]{1,16}".prop_map(Value::String),
        (-1_000_000_i64..=1_000_000_i64).prop_map(|n| json!(n)),
        (-1000_i32..=1000_i32).prop_map(|n| json!(f64::from(n) / 4.0)),
    ]
}

fn valid_request_id() -> impl Strategy<Value = String> {
    "[A-Za-z0-9._-]{1,24}"
}

fn method_params(index: usize, req_id: &str) -> (&'static str, Value, bool) {
    match index {
        0 => (
            "sessions/register",
            json!({"session_id": "s1", "workspace_id": "w1", "request_id": req_id}),
            false,
        ),
        1 => ("sessions/list", json!({}), false),
        2 => ("sessions/show", json!({"session_id": "s1"}), false),
        3 => (
            "sessions/end",
            json!({"session_id": "s1", "request_id": req_id}),
            false,
        ),
        4 => (
            "leases/acquire",
            json!({"session_id": "s1", "paths": ["src/a.rs"], "ttl_ms": 5000, "request_id": req_id}),
            false,
        ),
        5 => (
            "leases/release",
            json!({"session_id": "s1", "lease_id": "l1", "request_id": req_id}),
            false,
        ),
        6 => ("leases/list", json!({"session_id": "s1"}), false),
        7 => (
            "handoffs/create",
            json!({"session_id": "s1", "text": "next step", "paths": ["src/a.rs"], "request_id": req_id}),
            false,
        ),
        8 => ("handoffs/list", json!({"workspace_id": "w1"}), false),
        9 => (
            "gates/verify",
            json!({"workspace_id": "w1", "name": "ci", "tree_oid": "abc123", "door": "two-way"}),
            false,
        ),
        10 => (
            "gates/status",
            json!({"workspace_id": "w1", "door": "one-way"}),
            false,
        ),
        11 => ("state/snapshot", json!({"from_ms": 0}), false),
        12 => (
            "notifications/poll",
            json!({"after_seq": 0, "limit": 50}),
            false,
        ),
        _ => ("notifications/subscribe", json!({"after_seq": 0}), true),
    }
}

#[derive(Debug, Clone)]
enum Case {
    ValidOp {
        id: Option<Value>,
        method_index: usize,
        req_id: String,
    },
    Initialized {
        id: Option<Value>,
    },
    UnknownMethod {
        id: Option<Value>,
        method: String,
    },
    BadParams {
        id: Option<Value>,
        variant: u8,
    },
    BadEnvelope {
        variant: u8,
    },
}

fn case_strategy() -> impl Strategy<Value = Case> {
    let unknown = "[a-z]{1,8}/[a-z]{1,8}".prop_filter("must not be a known WCP method", |m| {
        !KNOWN_METHODS.contains(&m.as_str())
    });
    prop_oneof![
        4 => (prop::option::of(rpc_id()), 0_usize..14, valid_request_id()).prop_map(
            |(id, method_index, req_id)| Case::ValidOp { id, method_index, req_id }
        ),
        1 => prop::option::of(rpc_id()).prop_map(|id| Case::Initialized { id }),
        2 => (prop::option::of(rpc_id()), unknown).prop_map(|(id, method)| Case::UnknownMethod { id, method }),
        3 => (prop::option::of(rpc_id()), 0_u8..9).prop_map(|(id, variant)| Case::BadParams { id, variant }),
        2 => (0_u8..7).prop_map(|variant| Case::BadEnvelope { variant }),
    ]
}

fn build_case(case: &Case) -> Value {
    match case {
        Case::ValidOp {
            id,
            method_index,
            req_id,
        } => {
            let (method, params, _) = method_params(*method_index, req_id);
            let mut map = Map::new();
            map.insert("jsonrpc".into(), json!("2.0"));
            if let Some(id) = id {
                map.insert("id".into(), id.clone());
            }
            map.insert("method".into(), json!(method));
            map.insert("params".into(), params);
            Value::Object(map)
        }
        Case::Initialized { id } => {
            let mut map = Map::new();
            map.insert("jsonrpc".into(), json!("2.0"));
            if let Some(id) = id {
                map.insert("id".into(), id.clone());
            }
            map.insert("method".into(), json!("notifications/initialized"));
            Value::Object(map)
        }
        Case::UnknownMethod { id, method } => {
            let mut map = Map::new();
            map.insert("jsonrpc".into(), json!("2.0"));
            if let Some(id) = id {
                map.insert("id".into(), id.clone());
            }
            map.insert("method".into(), json!(method));
            map.insert("params".into(), json!({}));
            Value::Object(map)
        }
        Case::BadParams { id, variant } => {
            let (method, params) = match variant {
                0 => ("sessions/list", json!(["not", "an", "object"])),
                1 => ("sessions/register", json!({"session_id": "s1"})),
                2 => (
                    "sessions/register",
                    json!({"session_id": "s1", "workspace_id": "w1", "request_id": "bad id"}),
                ),
                3 => (
                    "leases/acquire",
                    json!({"session_id": "s1", "paths": ["a"], "ttl_ms": 0, "request_id": "r1"}),
                ),
                4 => (
                    "leases/acquire",
                    json!({"session_id": "s1", "paths": [123], "request_id": "r1"}),
                ),
                5 => (
                    "leases/acquire",
                    json!({"session_id": "s1", "paths": ["a"], "kind": "task", "request_id": "r1"}),
                ),
                6 => (
                    "leases/acquire",
                    json!({"session_id": "s1", "paths": ["a"], "mode": "shared", "request_id": "r1"}),
                ),
                7 => ("notifications/poll", json!({"limit": 201})),
                _ => (
                    "gates/status",
                    json!({"workspace_id": "w1", "door": "sideways"}),
                ),
            };
            let mut map = Map::new();
            map.insert("jsonrpc".into(), json!("2.0"));
            if let Some(id) = id {
                map.insert("id".into(), id.clone());
            }
            map.insert("method".into(), json!(method));
            map.insert("params".into(), params);
            Value::Object(map)
        }
        Case::BadEnvelope { variant } => match variant {
            0 => json!(42),
            1 => json!("not-an-object"),
            2 => json!(null),
            3 => json!({"jsonrpc": "1.0", "id": 1, "method": "sessions/list"}),
            4 => json!({"jsonrpc": "2.0", "id": true, "method": "sessions/list"}),
            5 => json!({"jsonrpc": "2.0", "id": [1], "method": "sessions/list"}),
            _ => json!({"jsonrpc": "2.0", "id": 1, "method": 99}),
        },
    }
}

fn check_case_action(case: &Case, action: &Action) -> Result<(), TestCaseError> {
    match case {
        Case::ValidOp {
            id,
            method_index,
            req_id,
        } => {
            let (_, _, is_sub) = method_params(*method_index, req_id);
            if is_sub {
                let Action::Subscribe(sub) = action else {
                    return Err(TestCaseError::fail("expected Subscribe action"));
                };
                prop_assert_eq!(sub.notify, id.is_none());
                if let Some(expected) = id {
                    prop_assert_eq!(&sub.id, expected);
                }
            } else {
                let Action::Call(call) = action else {
                    return Err(TestCaseError::fail("expected Call action"));
                };
                prop_assert_eq!(call.notify, id.is_none());
                if let Some(expected) = id {
                    prop_assert_eq!(&call.id, expected);
                }
            }
        }
        Case::Initialized { id: None } => {
            prop_assert!(matches!(action, Action::Silent));
        }
        Case::Initialized { id: Some(expected) } => {
            let Action::Reply(reply) = action else {
                return Err(TestCaseError::fail("initialized with id must reply"));
            };
            assert_matches_failure(reply, Some(-32600), Some(expected))?;
        }
        Case::UnknownMethod { id: None, .. } | Case::BadParams { id: None, .. } => {
            prop_assert!(matches!(action, Action::Silent));
        }
        Case::UnknownMethod {
            id: Some(expected), ..
        } => {
            let Action::Reply(reply) = action else {
                return Err(TestCaseError::fail("unknown method with id must reply"));
            };
            assert_matches_failure(reply, Some(-32601), Some(expected))?;
        }
        Case::BadParams {
            id: Some(expected), ..
        } => {
            let Action::Reply(reply) = action else {
                return Err(TestCaseError::fail("bad params with id must reply"));
            };
            assert_matches_failure(reply, Some(-32602), Some(expected))?;
        }
        Case::BadEnvelope { .. } => {
            let Action::Reply(reply) = action else {
                return Err(TestCaseError::fail("bad envelope must reply"));
            };
            assert_matches_failure(reply, Some(-32600), Some(&Value::Null))?;
        }
    }
    Ok(())
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/protocol/wcp.txt"
        )))),
        ..ProptestConfig::default()
    }
}

#[test]
fn empty_batch_and_parse_error_conform_to_the_wcp_schema() {
    assert_matches_failure(&parse_error(), Some(-32700), Some(&Value::Null)).unwrap();
    let Planned::Work { batch, actions } = plan_bytes(b"[]") else {
        panic!("empty batch must not be a parse error");
    };
    assert!(!batch);
    let [Action::Reply(reply)] = actions.as_slice() else {
        panic!("empty batch must yield one invalid-request reply");
    };
    assert_matches_failure(reply, Some(-32600), Some(&Value::Null)).unwrap();
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn wcp_initialize_requests_and_notifications_round_trip_against_the_schema(
        id in prop::option::of(rpc_id()),
        version in prop_oneof![Just("0.1".to_string()), "[0-9a-z.]{0,12}"],
        has_extra in any::<bool>(),
        skills in any::<bool>(),
        semantic in any::<bool>(),
    ) {
        let mut map = Map::new();
        map.insert("jsonrpc".into(), json!("2.0"));
        if let Some(ref id) = id {
            map.insert("id".into(), id.clone());
        }
        map.insert("method".into(), json!("wcp/initialize"));
        map.insert("params".into(), json!({"protocolVersion": version}));
        if has_extra {
            map.insert("extra".into(), json!({"kept": true}));
        }
        let value = Value::Object(map);
        let bytes = serde_json::to_vec(&value).unwrap();
        let back: Value = serde_json::from_slice(&bytes).unwrap();
        prop_assert_eq!(&back, &value);
        let Planned::Work { batch, actions } = plan_bytes(&bytes) else {
            return Err(TestCaseError::fail("valid JSON returned Planned::Parse"));
        };
        prop_assert!(!batch);
        match id {
            None => {
                assert_matches_notification(&value)?;
                prop_assert!(matches!(actions.as_slice(), [Action::Silent]));
                prop_assert!(planned_reply_ids(&actions).is_empty());
            }
            Some(expected_id) => {
                assert_matches_request(&value)?;
                let [Action::Discover(frame)] = actions.as_slice() else {
                    return Err(TestCaseError::fail("expected Discover action"));
                };
                prop_assert_eq!(frame, &value);
                prop_assert_eq!(planned_reply_ids(&actions), vec![expected_id.clone()]);
                let parsed = Frame::<serde_json::Number>::request(frame, true);
                let Frame::Request { id: wire_id, discovery } = parsed else {
                    return Err(TestCaseError::fail("expected typed discovery Request"));
                };
                if version == "0.1" {
                    prop_assert!(discovery.is_ok());
                    let reply = serde_json::to_value(success(
                        wire_id,
                        wcp_discovery(&["langspan_admit", "langspan_complete"], skills, semantic),
                    ))
                    .unwrap();
                    assert_matches_success(&reply, &expected_id)?;
                } else {
                    prop_assert!(matches!(discovery, Err(ErrorKind::UnsupportedVersion)));
                    let reply = serde_json::to_value(failure(
                        wire_id,
                        ErrorKind::UnsupportedVersion,
                    ))
                    .unwrap();
                    assert_matches_failure(&reply, Some(-32004), Some(&expected_id))?;
                }
            }
        }
    }

    #[test]
    fn wcp_methods_and_errors_return_the_specified_code_and_id(case in case_strategy()) {
        let value = build_case(&case);
        let bytes = serde_json::to_vec(&value).unwrap();
        let Planned::Work { batch, actions } = plan_bytes(&bytes) else {
            return Err(TestCaseError::fail("valid JSON returned Planned::Parse"));
        };
        prop_assert!(!batch);
        prop_assert_eq!(actions.len(), 1);
        check_case_action(&case, &actions[0])?;
    }

    #[test]
    fn wcp_batches_preserve_each_items_action_error_code_and_id(
        cases in prop::collection::vec(case_strategy(), 1..8),
    ) {
        let batch_value = Value::Array(cases.iter().map(build_case).collect());
        let bytes = serde_json::to_vec(&batch_value).unwrap();
        let Planned::Work { batch, actions } = plan_bytes(&bytes) else {
            return Err(TestCaseError::fail("valid batch JSON returned Planned::Parse"));
        };
        prop_assert!(batch);
        prop_assert_eq!(actions.len(), cases.len());
        for (case, action) in cases.iter().zip(actions.iter()) {
            check_case_action(case, action)?;
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_plan_bytes_and_yield_schema_errors(
        bytes in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        match plan_bytes(&bytes) {
            Planned::Parse => {
                prop_assert!(serde_json::from_slice::<Value>(&bytes).is_err());
                assert_matches_failure(&parse_error(), Some(-32700), Some(&Value::Null))?;
            }
            Planned::Work { actions, .. } => {
                prop_assert!(serde_json::from_slice::<Value>(&bytes).is_ok());
                for action in &actions {
                    if let Action::Reply(reply) = action {
                        assert_matches_failure(reply, None, None)?;
                    }
                }
            }
        }
    }

    #[test]
    fn wcp_initialize_with_non_object_params_yields_invalid_params_with_its_id(
        id in rpc_id(),
        bad_params in prop_oneof![
            Just(Value::Null),
            Just(json!(true)),
            Just(json!(7)),
            Just(json!("0.1")),
            Just(json!(["0.1"])),
        ],
    ) {
        let value = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "wcp/initialize",
            "params": bad_params,
        });
        let bytes = serde_json::to_vec(&value).unwrap();
        let Planned::Work { batch, actions } = plan_bytes(&bytes) else {
            return Err(TestCaseError::fail("valid JSON returned Planned::Parse"));
        };
        prop_assert!(!batch);
        let [Action::Discover(frame)] = actions.as_slice() else {
            return Err(TestCaseError::fail("expected Discover for wcp/initialize"));
        };
        let Frame::Request {
            id: wire_id,
            discovery: Err(ErrorKind::InvalidParams),
        } = Frame::<serde_json::Number>::request(
            frame,
            frame.get("params").is_some_and(Value::is_object),
        )
        else {
            return Err(TestCaseError::fail("expected InvalidParams for non-object params"));
        };
        let reply = serde_json::to_value(failure(wire_id, ErrorKind::InvalidParams)).unwrap();
        assert_matches_failure(&reply, Some(-32602), Some(&id))?;
    }
}

fn typed_keys(method: &str) -> &'static [(&'static str, char)] {
    match method {
        "sessions/register" => &[
            ("session_id", 's'),
            ("workspace_id", 's'),
            ("parent", 'o'),
            ("headless", 'b'),
        ],
        "sessions/show" | "sessions/end" => &[("session_id", 's')],
        "leases/acquire" => &[
            ("session_id", 's'),
            ("paths", 'a'),
            ("ttl_ms", 'n'),
            ("kind", 'o'),
            ("mode", 'o'),
        ],
        "leases/release" => &[("session_id", 's'), ("lease_id", 's')],
        "leases/list" => &[("session_id", 'o')],
        "handoffs/create" => &[("session_id", 's'), ("text", 's'), ("paths", 'a')],
        "handoffs/list" => &[("workspace_id", 'o')],
        "gates/verify" => &[
            ("workspace_id", 's'),
            ("name", 's'),
            ("tree_oid", 's'),
            ("door", 'o'),
        ],
        "gates/status" => &[("workspace_id", 's'), ("tree_oid", 'o'), ("door", 'o')],
        "state/snapshot" => &[("root", 'o'), ("from_ms", 'n')],
        "notifications/poll" => &[("after_seq", 'n'), ("limit", 'n')],
        "notifications/subscribe" => &[("after_seq", 'n')],
        _ => &[],
    }
}

fn wrong_type(kind: char, pick: usize) -> Value {
    let candidates: Vec<Value> = [
        json!(7),
        json!(true),
        json!(["x"]),
        json!({"x": 1}),
        json!("x"),
    ]
    .into_iter()
    .filter(|value| match kind {
        's' | 'o' => !value.is_string(),
        'a' => !value.is_array(),
        'n' => !value.is_number(),
        _ => !value.is_boolean(),
    })
    .collect();
    candidates[pick % candidates.len()].clone()
}

fn shape_key(shape: &Shape) -> Value {
    match shape {
        Shape::Register => json!("register"),
        Shape::SessionList => json!("session_list"),
        Shape::SessionShow { session_id } => json!({"session_show": session_id}),
        Shape::SessionEnd => json!("session_end"),
        Shape::Acquire => json!("acquire"),
        Shape::Release => json!("release"),
        Shape::LeaseList { session_id } => json!({"lease_list": session_id}),
        Shape::HandoffCreate => json!("handoff_create"),
        Shape::HandoffList { workspace_id } => json!({"handoff_list": workspace_id}),
        Shape::Verify => json!("verify"),
        Shape::GateStatus { tree_oid } => json!({"gate_status": tree_oid}),
        Shape::Snapshot => json!("snapshot"),
        Shape::Poll { after } => json!({"poll": after}),
    }
}

fn fingerprint(planned: &Planned) -> Value {
    let Planned::Work { batch, actions } = planned else {
        return json!("parse");
    };
    let items: Vec<Value> = actions
        .iter()
        .map(|action| match action {
            Action::Reply(reply) => json!({"reply": reply}),
            Action::Silent => json!("silent"),
            Action::Discover(frame) => json!({"discover": frame}),
            Action::Call(call) => json!({
                "call": call.id,
                "notify": call.notify,
                "door": call.door,
                "command": call.command,
                "shape": shape_key(&call.shape),
                "request_id": call.explicit_request_id.then(|| call.request_id.clone()),
            }),
            Action::Subscribe(sub) => {
                json!({"subscribe": sub.id, "after": sub.after, "notify": sub.notify})
            }
        })
        .collect();
    json!({"batch": batch, "actions": items})
}

#[test]
fn a_plan_that_differs_only_in_call_shape_has_a_different_fingerprint() {
    let bytes = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sessions/register",
        "params": {"session_id": "s1", "workspace_id": "w1", "request_id": "r1"},
    }))
    .unwrap();
    let same = plan_bytes(&bytes);
    let mut changed = plan_bytes(&bytes);
    let Planned::Work { actions, .. } = &mut changed else {
        panic!("valid JSON returned Planned::Parse");
    };
    let [Action::Call(call)] = actions.as_mut_slice() else {
        panic!("sessions/register must plan one call");
    };
    call.shape = Shape::SessionList;
    assert_eq!(fingerprint(&same), fingerprint(&plan_bytes(&bytes)));
    assert_ne!(fingerprint(&same), fingerprint(&changed));
}

fn single_action(value: &Value) -> Result<Action, TestCaseError> {
    let Planned::Work { batch, mut actions } = plan_bytes(&serde_json::to_vec(value).unwrap())
    else {
        return Err(TestCaseError::fail("valid JSON returned Planned::Parse"));
    };
    prop_assert!(!batch);
    prop_assert_eq!(actions.len(), 1);
    Ok(actions.remove(0))
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_frame_without_method_is_an_invalid_request_with_a_null_id(
        id in prop::option::of(rpc_id()),
        params in prop::option::of(Just(json!({"session_id": "s1"}))),
    ) {
        let mut map = Map::new();
        map.insert("jsonrpc".into(), json!("2.0"));
        if let Some(id) = id {
            map.insert("id".into(), id);
        }
        if let Some(params) = params {
            map.insert("params".into(), params);
        }
        let Action::Reply(reply) = single_action(&Value::Object(map))? else {
            return Err(TestCaseError::fail("a frame without method must reply"));
        };
        assert_matches_failure(&reply, Some(-32600), Some(&Value::Null))?;
    }

    #[test]
    fn a_wrong_param_type_is_invalid_params_with_the_request_id(
        id in prop::option::of(rpc_id()),
        method_index in 0_usize..14,
        key_pick in any::<usize>(),
        value_pick in any::<usize>(),
    ) {
        let (method, mut params, _) = method_params(method_index, "r1");
        let mut keys = typed_keys(method).to_vec();
        if method != "notifications/subscribe" {
            keys.push(("request_id", 's'));
        }
        let (key, kind) = keys[key_pick % keys.len()];
        params[key] = wrong_type(kind, value_pick);
        let mut map = Map::new();
        map.insert("jsonrpc".into(), json!("2.0"));
        if let Some(ref id) = id {
            map.insert("id".into(), id.clone());
        }
        map.insert("method".into(), json!(method));
        map.insert("params".into(), params.clone());
        let action = single_action(&Value::Object(map))?;
        match id {
            None => prop_assert!(matches!(action, Action::Silent), "{method} {params}"),
            Some(expected) => {
                let Action::Reply(reply) = action else {
                    return Err(TestCaseError::fail(format!("{method} {params} did not reply")));
                };
                assert_matches_failure(&reply, Some(-32602), Some(&expected))?;
            }
        }
    }

    #[test]
    fn an_operational_call_outside_the_request_schema_keeps_its_id_and_error_replies(
        id in rpc_id(),
        method_index in 0_usize..14,
        req_id in valid_request_id(),
    ) {
        let (method, params, _) = method_params(method_index, &req_id);
        let value = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        // spec.md: only wcp/initialize has a request binding in schema.json, so
        // operational calls are checked against the planner contract instead.
        // If the schema gains a method, this fails until a round-trip covers it.
        prop_assert_eq!(
            &schema()["$defs"]["request"]["properties"]["method"]["enum"],
            &json!(["wcp/initialize"])
        );
        prop_assert!(assert_matches_request(&value).is_err(), "{method} is in the schema");
        let action = single_action(&value)?;
        let planned_id = match &action {
            Action::Call(call) => &call.id,
            Action::Subscribe(sub) => &sub.id,
            _ => return Err(TestCaseError::fail(format!("{method} did not plan a call"))),
        };
        prop_assert_eq!(planned_id, &id);
        prop_assert_eq!(planned_reply_ids(std::slice::from_ref(&action)), vec![id.clone()]);
        for reply in [coordinator_lost(&id), unavailable(&id, OWNER_ONLY_SUMMARY)] {
            assert_matches_failure(&reply, Some(-32603), Some(&id))?;
        }
    }

    #[test]
    fn the_same_bytes_give_the_same_plan(
        bytes in prop_oneof![
            prop::collection::vec(any::<u8>(), 0..256),
            prop::collection::vec(case_strategy(), 0..6).prop_map(|cases| {
                serde_json::to_vec(&Value::Array(cases.iter().map(build_case).collect())).unwrap()
            }),
            case_strategy().prop_map(|case| serde_json::to_vec(&build_case(&case)).unwrap()),
        ],
    ) {
        prop_assert_eq!(fingerprint(&plan_bytes(&bytes)), fingerprint(&plan_bytes(&bytes)));
    }
}
