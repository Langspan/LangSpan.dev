mod format;
mod plan;

pub(crate) use format::{
    bound_reply, budget_exceeded, encode_line, event_notification, failure, invalid_request,
    lost_line, parse_error, reserved_budget, subscribed, success, unavailable_line,
};
pub(crate) use plan::{Action, Call, Planned, Shape, plan_bytes};

use serde_json::Value;

pub(crate) fn is_frame(bytes: &[u8]) -> bool {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => is_wcp_value(&value),
        Err(_) => has_jsonrpc_key(bytes),
    }
}

pub(crate) fn is_wcp_value(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        Value::Object(map) => map.contains_key("jsonrpc"),
        _ => false,
    }
}

pub(crate) fn expects_reply(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .is_some_and(|value| expects_value(&value))
}

pub(crate) fn reply_ids(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter(|item| expects_item(item))
            .map(frame_id)
            .collect(),
        other if expects_value(other) => vec![frame_id(other)],
        _ => Vec::new(),
    }
}

fn frame_id(value: &Value) -> Value {
    match value.get("id") {
        Some(id @ (Value::Null | Value::String(_) | Value::Number(_))) => id.clone(),
        _ => Value::Null,
    }
}

fn expects_value(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty() || items.iter().any(expects_item),
        Value::Object(_) => value.get("id").is_some(),
        _ => true,
    }
}

fn expects_item(value: &Value) -> bool {
    let Some(frame) = value.as_object() else {
        return true;
    };
    frame.contains_key("id")
        || frame.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || !frame.get("method").is_some_and(Value::is_string)
}

pub(crate) fn is_server_notification(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    let Some(frame) = value.as_object() else {
        return false;
    };
    frame.contains_key("method") && !frame.contains_key("id")
}

fn has_jsonrpc_key(bytes: &[u8]) -> bool {
    let needle = b"\"jsonrpc\"";
    bytes.windows(needle.len()).any(|window| window == needle)
}
