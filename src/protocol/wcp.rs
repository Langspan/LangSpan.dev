mod format;
mod plan;
#[cfg(test)]
mod properties;

pub(crate) use format::{
    OWNER_ONLY_SUMMARY, SUBSCRIPTIONS_FULL_SUMMARY, bound_reply, budget_exceeded, encode_line,
    event_notification, failure, invalid_request, lost_line, parse_error, reply_budget_refusal,
    subscribed, success, unavailable_line,
};
pub(crate) use plan::{Action, Call, Planned, Shape, plan_bytes, plan_frame, planned_reply_ids};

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
