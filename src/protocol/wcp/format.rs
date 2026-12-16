use super::plan::{Action, Shape, reply_id};
use crate::protocol::{Response, encode};
use langspan_core::Event;
use langspan_core::wcp::{ErrorKind, Id, failure as wire_failure};
use serde_json::{Value, json};

const SUMMARY_LIMIT: usize = 512;
const LONGEST_READ_REQUEST_ID: &str = "wcp.read.4294967295.18446744073709551615";
pub(crate) const OWNER_ONLY_SUMMARY: &str = "The coordinator endpoint is not an owner-only socket.";
pub(crate) const SUBSCRIPTIONS_FULL_SUMMARY: &str = "the coordinator holds 64 open connections already; close one, or read events with notifications/poll";

pub(crate) fn encode_line(value: &Value) -> Vec<u8> {
    match encode(value) {
        Ok(bytes) => bytes,
        Err(_) => encode(&invalid_request()).unwrap_or_default(),
    }
}

pub(crate) fn bound_reply(value: &Value) -> Value {
    if encode(value).is_ok() {
        return value.clone();
    }
    match value {
        Value::Array(items) => bound_array(items),
        item => shrink_target(item).unwrap_or_else(invalid_request),
    }
}

pub(crate) fn batch_fits(actions: &[Action]) -> bool {
    let mut slots = Vec::new();
    for action in actions {
        let Some(slot) = reserve_slot(action) else {
            continue;
        };
        if encode(&slot).is_err() {
            return false;
        }
        slots.push(slot);
    }
    slots.is_empty() || encode(&Value::Array(slots)).is_ok()
}

pub(crate) fn reply_budget_refusal(batch: bool, actions: &[Action]) -> Option<Value> {
    let summary = if batch {
        if batch_fits(actions) {
            return None;
        }
        "Batch reply budget exceeds 64 KiB; send fewer requests per batch."
    } else {
        let slot = reserve_slot(actions.first()?)?;
        if encode(&slot).is_ok() {
            return None;
        }
        "Reply budget exceeds 64 KiB; shorten the request identifiers."
    };
    Some(budget_exceeded(&Value::Null, summary))
}

fn reserve_slot(action: &Action) -> Option<Value> {
    let id = reply_id(action)?;
    let transport = unavailable(&id, OWNER_ONLY_SUMMARY);
    let dispatch = match action {
        Action::Call(call) => {
            let key = if call.explicit_request_id {
                call.request_id.as_str()
            } else {
                LONGEST_READ_REQUEST_ID
            };
            reserved_budget(
                &call.id,
                key,
                matches!(call.shape, Shape::Acquire | Shape::Release),
            )
        }
        Action::Subscribe(sub) => budget_exceeded(&sub.id, SUBSCRIPTIONS_FULL_SUMMARY),
        Action::Reply(value) => min_by_len(value.clone(), budget_from(value)),
        Action::Discover(_) => budget_from(&json!({"id": id})),
        Action::Silent => return None,
    };
    Some(max_by_len(dispatch, transport))
}

fn min_by_len(left: Value, right: Value) -> Value {
    if json_len(&right) < json_len(&left) {
        right
    } else {
        left
    }
}

fn max_by_len(left: Value, right: Value) -> Value {
    if json_len(&right) > json_len(&left) {
        right
    } else {
        left
    }
}

pub(crate) fn reserved_budget(id: &Value, request_id: &str, names_lease: bool) -> Value {
    let mut result = serde_json::Map::new();
    result.insert("door".into(), json!("two-way"));
    result.insert("replayed".into(), json!(false));
    result.insert("generation".into(), json!(u64::MAX));
    result.insert("request_id".into(), json!(request_id));
    if names_lease {
        result.insert("lease_valid".into(), json!(false));
    }
    budget_from(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": Value::Object(result)
    }))
}

fn budget_from(reply: &Value) -> Value {
    let id = reply.get("id").cloned().unwrap_or(Value::Null);
    let source = reply.get("result").or_else(|| reply.pointer("/error/data"));
    let door = source
        .and_then(|body| body.get("door"))
        .and_then(Value::as_str)
        .unwrap_or("two-way");
    let mut err = failure(
        &id,
        -32002,
        "BUDGET_EXCEEDED",
        "Reply exceeds 64 KiB.",
        door,
        json!({}),
        None,
    );
    if let Some(source) = source
        && let Some(data) = err
            .pointer_mut("/error/data")
            .and_then(Value::as_object_mut)
    {
        for key in ["replayed", "generation", "request_id", "lease_valid"] {
            if let Some(value) = source.get(key) {
                data.insert(key.to_string(), value.clone());
            }
        }
    }
    err
}

fn bound_array(items: &[Value]) -> Value {
    let mut fitted: Vec<Value> = items
        .iter()
        .map(|item| {
            if encode(item).is_ok() {
                item.clone()
            } else {
                shrink_target(item).unwrap_or_else(invalid_request)
            }
        })
        .collect();
    while encode(&Value::Array(fitted.clone())).is_err() {
        let Some(index) = shrink_index(&fitted) else {
            return prefix_that_fits(fitted);
        };
        fitted[index] = shrink_target(&fitted[index]).unwrap_or_else(invalid_request);
    }
    Value::Array(fitted)
}

fn shrink_index(items: &[Value]) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (index, item) in items.iter().enumerate() {
        if shrink_target(item).is_none() {
            continue;
        }
        let size = json_len(item);
        if best.as_ref().is_none_or(|(_, largest)| size > *largest) {
            best = Some((index, size));
        }
    }
    best.map(|(index, _)| index)
}

fn shrink_target(item: &Value) -> Option<Value> {
    let compact = budget_from(item);
    if encode(&compact).is_ok() && json_len(&compact) < json_len(item) {
        return Some(compact);
    }
    if encode(item).is_err() {
        let bare = invalid_request();
        if json_len(&bare) < json_len(item) {
            return Some(bare);
        }
    }
    None
}

fn prefix_that_fits(items: Vec<Value>) -> Value {
    let mut kept = Vec::new();
    for item in items {
        kept.push(item);
        if encode(&Value::Array(kept.clone())).is_err() {
            kept.pop();
            break;
        }
    }
    if kept.is_empty() {
        invalid_request()
    } else {
        Value::Array(kept)
    }
}

fn json_len(value: &Value) -> usize {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
}

fn wire_id(id: &Value) -> Id<serde_json::Number> {
    match id {
        Value::String(text) => Id::Text(text.clone()),
        Value::Number(number) => Id::Number(number.clone()),
        _ => Id::Null,
    }
}

fn from_wire(id: &Value, kind: ErrorKind) -> Value {
    serde_json::to_value(wire_failure(wire_id(id), kind)).unwrap_or(Value::Null)
}

pub(crate) fn discovery_failure(id: &Value, kind: ErrorKind, summary: &str) -> Value {
    let mut value = from_wire(id, kind);
    if let Some(data) = value
        .get_mut("error")
        .and_then(Value::as_object_mut)
        .and_then(|error| error.get_mut("data"))
        .and_then(Value::as_object_mut)
    {
        data.insert("summary".into(), Value::String(bound(summary)));
    }
    value
}

pub(crate) fn parse_error() -> Value {
    from_wire(&Value::Null, ErrorKind::Parse)
}

pub(crate) fn invalid_request() -> Value {
    invalid_request_id(&Value::Null)
}

pub(crate) fn invalid_request_id(id: &Value) -> Value {
    from_wire(id, ErrorKind::InvalidRequest)
}

pub(crate) fn method_not_found(id: &Value) -> Value {
    from_wire(id, ErrorKind::MethodNotFound)
}

pub(crate) fn invalid_params(id: &Value, summary: &str) -> Value {
    discovery_failure(id, ErrorKind::InvalidParams, summary)
}

pub(crate) fn budget_exceeded(id: &Value, summary: &str) -> Value {
    failure(
        id,
        -32002,
        "BUDGET_EXCEEDED",
        summary,
        "two-way",
        json!({}),
        None,
    )
}

pub(crate) fn coordinator_lost(id: &Value) -> Value {
    from_wire(id, ErrorKind::Internal)
}

pub(crate) fn unavailable(id: &Value, summary: &str) -> Value {
    discovery_failure(id, ErrorKind::Internal, summary)
}

pub(crate) fn lost_line(ids: &[Value], batch: bool) -> Vec<u8> {
    framed(ids, batch, coordinator_lost)
}

pub(crate) fn unavailable_line(ids: &[Value], summary: &str, batch: bool) -> Vec<u8> {
    framed(ids, batch, |id| unavailable(id, summary))
}

fn framed(ids: &[Value], batch: bool, one: impl Fn(&Value) -> Value) -> Vec<u8> {
    if batch || ids.len() != 1 {
        encode_line(&Value::Array(ids.iter().map(one).collect()))
    } else {
        encode_line(&one(&ids[0]))
    }
}

pub(crate) fn subscribed(id: &Value, after: u64) -> Value {
    local_ok(
        id,
        json!({"subscribed": true, "after_seq": after}),
        "Subscribed to later events.",
        "two-way",
    )
}

pub(crate) fn event_notification(seq: u64, event: &Event) -> Value {
    let summary = event_summary(event);
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/event",
        "params": {
            "structured": {"seq": seq, "event": event},
            "summary": summary,
            "door": "two-way"
        }
    })
}

pub(crate) fn success(
    id: &Value,
    structured: Value,
    summary: &str,
    door: &str,
    meta: &Response,
) -> Value {
    let mut result = serde_json::Map::new();
    result.insert("structured".into(), structured);
    result.insert("summary".into(), Value::String(bound(summary)));
    result.insert("door".into(), Value::String(door.to_string()));
    insert_meta(&mut result, meta);
    json!({"jsonrpc":"2.0","id":id,"result":Value::Object(result)})
}

pub(crate) fn failure(
    id: &Value,
    code: i32,
    message: &str,
    summary: &str,
    door: &str,
    structured: Value,
    meta: Option<&Response>,
) -> Value {
    let mut data = serde_json::Map::new();
    data.insert("structured".into(), structured);
    data.insert("summary".into(), Value::String(bound(summary)));
    data.insert("door".into(), Value::String(door.to_string()));
    if let Some(meta) = meta {
        insert_meta(&mut data, meta);
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message, "data": Value::Object(data)}
    })
}

pub(crate) fn bound(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() + ch.len_utf8() > SUMMARY_LIMIT {
            break;
        }
        out.push(ch);
    }
    out
}

fn local_ok(id: &Value, structured: Value, summary: &str, door: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "structured": structured,
            "summary": bound(summary),
            "door": door
        }
    })
}

fn insert_meta(body: &mut serde_json::Map<String, Value>, meta: &Response) {
    body.insert("replayed".into(), Value::Bool(meta.replayed));
    body.insert("generation".into(), json!(meta.generation));
    body.insert("request_id".into(), Value::String(meta.request_id.clone()));
    if let Some(valid) = meta.lease_valid {
        body.insert("lease_valid".into(), Value::Bool(valid));
    }
}

fn event_summary(event: &Event) -> String {
    let value = serde_json::to_value(event).unwrap_or(Value::Null);
    let name = value.get("type").and_then(Value::as_str).unwrap_or("event");
    bound(&format!("event {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn success_like(id: u64, blob: &str) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "structured": {"blob": blob},
                "summary": "ok",
                "door": "two-way",
                "replayed": false,
                "generation": 3,
                "request_id": format!("req-{id}")
            }
        })
    }

    #[test]
    fn a_fitting_reply_is_unchanged() {
        let reply = success_like(1, "ok");
        assert_eq!(bound_reply(&reply), reply);
    }

    #[test]
    fn an_oversized_reply_keeps_its_id_and_replay_meta() {
        let reply = success_like(7, &"x".repeat(70_000));
        assert!(encode(&reply).is_err());
        let fitted = bound_reply(&reply);
        assert!(encode(&fitted).is_ok());
        assert_eq!(fitted["id"], json!(7));
        assert_eq!(fitted["error"]["code"], json!(-32002));
        assert_eq!(fitted["error"]["message"], json!("BUDGET_EXCEEDED"));
        assert_eq!(fitted["error"]["data"]["replayed"], json!(false));
        assert_eq!(fitted["error"]["data"]["generation"], json!(3));
        assert_eq!(fitted["error"]["data"]["request_id"], json!("req-7"));
    }

    #[test]
    fn a_batch_over_one_frame_stays_an_array_of_the_same_ids() {
        let blob = "y".repeat(400);
        let batch = Value::Array((0..200).map(|id| success_like(id, &blob)).collect());
        assert!(encode(&batch).is_err());
        let fitted = bound_reply(&batch);
        let encoded = encode(&fitted).expect("one frame");
        assert!(encoded.len() <= crate::protocol::MAX_FRAME_BYTES);
        let items = fitted.as_array().expect("array");
        assert_eq!(items.len(), 200);
        for (index, item) in items.iter().enumerate() {
            assert_eq!(item["id"], json!(index));
            let meta = item
                .get("result")
                .or_else(|| item.pointer("/error/data"))
                .expect("meta");
            assert!(meta.get("replayed").is_some(), "{item}");
            assert_eq!(meta["request_id"], json!(format!("req-{index}")));
            if let Some(error) = item.get("error") {
                assert_eq!(error["code"], json!(-32002));
            }
        }
        assert!(items.iter().any(|item| item.get("error").is_some()));
    }

    #[test]
    fn a_real_budget_error_fits_in_its_reservation() {
        let id = json!("call-1");
        let reserved = reserved_budget(&id, "request-1", true);
        let actual = budget_from(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "structured": {"x": "y".repeat(80)},
                "summary": "ok",
                "door": "one-way",
                "replayed": true,
                "generation": 4,
                "request_id": "request-1",
                "lease_valid": true
            }
        }));
        assert!(json_len(&actual) <= json_len(&reserved));
        assert!(encode(&reserved).is_ok());
    }

    #[test]
    fn batch_fits_covers_transport_errors_up_to_the_first_exceeding_size() {
        let make_batch = |count: usize, method: &str, with_key: bool| -> Value {
            Value::Array(
                (0..count)
                    .map(|index| {
                        let params = if with_key {
                            json!({
                                "session_id": format!("s{index:03}"),
                                "workspace_id": "w",
                                "request_id": format!("q{index:03}")
                            })
                        } else if method == "wcp/initialize" {
                            json!({"protocolVersion": "0.1"})
                        } else {
                            json!({})
                        };
                        json!({
                            "jsonrpc": "2.0",
                            "id": index,
                            "method": method,
                            "params": params
                        })
                    })
                    .collect(),
            )
        };
        for (method, with_key, expected_max) in [
            ("wcp/initialize", false, 352usize),
            ("sessions/register", true, 290usize),
            ("state/snapshot", false, 250usize),
        ] {
            let (batch_ok, actions_ok) =
                super::super::plan::plan_frame(&make_batch(expected_max, method, with_key));
            assert!(batch_ok);
            assert!(batch_fits(&actions_ok), "{method} at {expected_max}");
            let ids = super::super::plan::planned_reply_ids(&actions_ok);
            for line in [
                unavailable_line(&ids, OWNER_ONLY_SUMMARY, true),
                lost_line(&ids, true),
            ] {
                assert!(line.len() <= crate::protocol::MAX_FRAME_BYTES);
                let parsed: Value = serde_json::from_slice(&line).unwrap();
                let items = parsed.as_array().unwrap();
                assert_eq!(items.len(), expected_max);
                for (index, item) in items.iter().enumerate() {
                    assert_eq!(item["id"], json!(index));
                    assert_eq!(item["error"]["code"], json!(-32603));
                }
            }
            let (batch_over, actions_over) =
                super::super::plan::plan_frame(&make_batch(expected_max + 1, method, with_key));
            assert!(batch_over);
            assert!(
                !batch_fits(&actions_over),
                "{method} should refuse {}",
                expected_max + 1
            );
        }
    }

    #[test]
    fn discovery_error_paths_serialize_from_the_core_wire_types() {
        let canonical = |id: &Value, kind: ErrorKind, built: Value| {
            assert_eq!(
                built,
                serde_json::to_value(wire_failure(wire_id(id), kind)).unwrap()
            );
        };
        canonical(&Value::Null, ErrorKind::Parse, parse_error());
        canonical(&Value::Null, ErrorKind::InvalidRequest, invalid_request());
        canonical(
            &json!("call"),
            ErrorKind::InvalidRequest,
            invalid_request_id(&json!("call")),
        );
        canonical(
            &json!(7),
            ErrorKind::MethodNotFound,
            method_not_found(&json!(7)),
        );
        canonical(
            &json!("call"),
            ErrorKind::Internal,
            coordinator_lost(&json!("call")),
        );

        let params = invalid_params(&json!("call"), "params must be an object.");
        let typed_params = serde_json::to_value(wire_failure(
            Id::<serde_json::Number>::Text("call".into()),
            ErrorKind::InvalidParams,
        ))
        .unwrap();
        assert_eq!(params["error"]["code"], typed_params["error"]["code"]);
        assert_eq!(params["error"]["message"], typed_params["error"]["message"]);
        assert_eq!(
            params["error"]["data"]["structured"],
            typed_params["error"]["data"]["structured"]
        );
        assert_eq!(
            params["error"]["data"]["door"],
            typed_params["error"]["data"]["door"]
        );
        assert_eq!(params["id"], json!("call"));
        assert_eq!(
            params["error"]["data"]["summary"],
            "params must be an object."
        );

        let down = unavailable(&json!(7), "The coordinator is not accepting connections.");
        let typed_down = serde_json::to_value(wire_failure(
            Id::<serde_json::Number>::Number(7.into()),
            ErrorKind::Internal,
        ))
        .unwrap();
        assert_eq!(down["error"]["code"], typed_down["error"]["code"]);
        assert_eq!(down["error"]["message"], typed_down["error"]["message"]);
        assert_eq!(down["id"], json!(7));
        assert_eq!(
            down["error"]["data"]["summary"],
            "The coordinator is not accepting connections."
        );
        assert_ne!(
            down["error"]["data"]["summary"],
            typed_down["error"]["data"]["summary"]
        );

        let note = json!({"jsonrpc":"2.0","id":"n","method":"notifications/initialized"});
        let (_, actions) = super::super::plan::plan_frame(&note);
        let super::super::plan::Action::Reply(reply) = &actions[0] else {
            panic!("initialized request produced no reply");
        };
        let typed_note = serde_json::to_value(wire_failure(
            Id::<serde_json::Number>::Text("n".into()),
            ErrorKind::InvalidRequest,
        ))
        .unwrap();
        assert_eq!(reply["error"]["code"], typed_note["error"]["code"]);
        assert_eq!(reply["error"]["message"], typed_note["error"]["message"]);
        assert_eq!(
            reply["error"]["data"]["summary"],
            "notifications/initialized is a notification."
        );
    }
}
