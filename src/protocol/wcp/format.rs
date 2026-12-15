use crate::protocol::{Response, encode};
use langspan_core::Event;
use serde_json::{Value, json};

const SUMMARY_LIMIT: usize = 512;

pub(crate) fn encode_line(value: &Value) -> Vec<u8> {
    match encode(value) {
        Ok(bytes) => bytes,
        Err(_) => encode(&invalid_request()).unwrap_or_default(),
    }
}

pub(crate) fn parse_error() -> Value {
    failure(
        &Value::Null,
        -32700,
        "PARSE_ERROR",
        "Expected a JSON request.",
        "two-way",
        json!({}),
        None,
    )
}

pub(crate) fn invalid_request() -> Value {
    invalid_request_id(&Value::Null)
}

pub(crate) fn invalid_request_id(id: &Value) -> Value {
    failure(
        id,
        -32600,
        "INVALID_REQUEST",
        "Expected a JSON-RPC 2.0 request.",
        "two-way",
        json!({}),
        None,
    )
}

pub(crate) fn method_not_found(id: &Value) -> Value {
    failure(
        id,
        -32601,
        "METHOD_NOT_FOUND",
        "Unknown WCP method.",
        "two-way",
        json!({}),
        None,
    )
}

pub(crate) fn invalid_params(id: &Value, summary: &str) -> Value {
    failure(
        id,
        -32602,
        "INVALID_PARAMS",
        summary,
        "two-way",
        json!({}),
        None,
    )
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
    failure(
        id,
        -32603,
        "INTERNAL_ERROR",
        "The coordinator did not return a WCP reply.",
        "two-way",
        json!({}),
        None,
    )
}

pub(crate) fn unavailable(id: &Value, summary: &str) -> Value {
    failure(
        id,
        -32603,
        "INTERNAL_ERROR",
        summary,
        "two-way",
        json!({}),
        None,
    )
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
