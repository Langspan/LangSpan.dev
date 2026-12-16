use super::format::{invalid_params, invalid_request_id, method_not_found};
use langspan_core::wcp::{ErrorKind, Frame};
use langspan_core::{Command, validate_request_id};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

enum Key {
    Durable,
    Read,
}

static READ_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Call {
    pub id: Value,
    pub request_id: String,
    pub explicit_request_id: bool,
    pub command: Box<Command>,
    pub shape: Shape,
    pub door: String,
    pub notify: bool,
}

pub(crate) struct Subscribe {
    pub id: Value,
    pub after: Option<u64>,
    pub notify: bool,
}

pub(crate) enum Action {
    Reply(Value),
    Silent,
    Discover(Value),
    Call(Call),
    Subscribe(Subscribe),
}

pub(crate) enum Shape {
    Register,
    SessionList,
    SessionShow { session_id: String },
    SessionEnd,
    Acquire,
    Release,
    LeaseList { session_id: Option<String> },
    HandoffCreate,
    HandoffList { workspace_id: Option<String> },
    Verify,
    GateStatus { tree_oid: Option<String> },
    Snapshot,
    Poll { after: u64 },
}

pub(crate) enum Planned {
    Parse,
    Work { batch: bool, actions: Vec<Action> },
}

pub(crate) fn plan_bytes(bytes: &[u8]) -> Planned {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Planned::Parse;
    };
    let (batch, actions) = plan_frame(&value);
    Planned::Work { batch, actions }
}

pub(crate) fn plan_frame(value: &Value) -> (bool, Vec<Action>) {
    match value {
        Value::Array(items) if items.is_empty() => {
            (false, vec![Action::Reply(invalid_request_id(&Value::Null))])
        }
        Value::Array(items) => (true, items.iter().map(plan_value).collect()),
        other => (false, vec![plan_value(other)]),
    }
}

pub(crate) fn reply_id(action: &Action) -> Option<Value> {
    match action {
        Action::Call(call) if !call.notify => Some(call.id.clone()),
        Action::Subscribe(sub) if !sub.notify => Some(sub.id.clone()),
        Action::Reply(value) => Some(value.get("id").cloned().unwrap_or(Value::Null)),
        Action::Discover(frame) => Some(frame.get("id").cloned().unwrap_or(Value::Null)),
        _ => None,
    }
}

pub(crate) fn planned_reply_ids(actions: &[Action]) -> Vec<Value> {
    actions.iter().filter_map(reply_id).collect()
}

fn plan_value(value: &Value) -> Action {
    if value.as_object().is_none() {
        return Action::Reply(invalid_request_id(&Value::Null));
    }
    if !rpc2(value) {
        return Action::Reply(invalid_request_id(&usable_id(value)));
    }
    let Ok(id) = request_id_value(value) else {
        return Action::Reply(invalid_request_id(&Value::Null));
    };
    let Some(method) = value.get("method").and_then(Value::as_str) else {
        return Action::Reply(invalid_request_id(&usable_id(value)));
    };
    if method == "notifications/initialized" && id.is_none() {
        return Action::Silent;
    }
    if method == "wcp/initialize" {
        return discovery_action(value, id.is_none());
    }
    let Ok(params) = params_of(value) else {
        return reply_or_silent(
            id,
            invalid_params(&usable_id(value), "params must be an object."),
        );
    };
    let id_value = id.clone().unwrap_or(Value::Null);
    match plan_method(method, &id_value, id.is_none(), &params) {
        Ok(action) => action,
        Err(summary) => reply_or_silent(id, invalid_params(&id_value, summary)),
    }
}

fn discovery_action(value: &Value, absent_id: bool) -> Action {
    let frame = if absent_id {
        Frame::<serde_json::Number>::notification(value)
    } else {
        Frame::<serde_json::Number>::request(
            value,
            value.get("params").is_some_and(Value::is_object),
        )
    };
    match frame {
        Frame::Notification => Action::Silent,
        Frame::Request { .. } => Action::Discover(value.clone()),
        Frame::Invalid => Action::Reply(invalid_request_id(&usable_id(value))),
    }
}

fn plan_method(
    method: &str,
    id: &Value,
    notify: bool,
    params: &Value,
) -> Result<Action, &'static str> {
    match method {
        "sessions/register" => plan_register(id, notify, params),
        "sessions/list" => Ok(read_call(
            id,
            notify,
            params,
            Command::Status,
            Shape::SessionList,
        )),
        "sessions/show" => plan_show(id, notify, params),
        "sessions/end" => plan_end(id, notify, params),
        "leases/acquire" => plan_acquire(id, notify, params),
        "leases/release" => plan_release(id, notify, params),
        "leases/list" => plan_lease_list(id, notify, params),
        "handoffs/create" => plan_handoff(id, notify, params),
        "handoffs/list" => plan_handoff_list(id, notify, params),
        "gates/verify" => plan_verify(id, notify, params),
        "gates/status" => plan_gate_status(id, notify, params),
        "state/snapshot" => plan_snapshot(id, notify, params),
        "notifications/poll" => plan_poll(id, notify, params),
        "notifications/subscribe" => plan_subscribe(id, notify, params),
        "notifications/initialized" => Ok(Action::Reply(super::format::discovery_failure(
            id,
            ErrorKind::InvalidRequest,
            "notifications/initialized is a notification.",
        ))),
        _ => Ok(reply_or_silent(
            if notify { None } else { Some(id.clone()) },
            method_not_found(id),
        )),
    }
}

fn plan_register(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    let workspace_id = required(params, "workspace_id")?;
    let parent = optional_string(params, "parent")?;
    let headless = flag(params, "headless")?;
    let command = Command::SessionRegister {
        session_id,
        workspace_id,
        parent,
        headless,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Register,
        "two-way",
        Key::Durable,
    ))
}

fn plan_show(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    Ok(read_call(
        id,
        notify,
        params,
        Command::Status,
        Shape::SessionShow { session_id },
    ))
}

fn plan_end(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    let command = Command::SessionEnd {
        session_id,
        trail: None,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::SessionEnd,
        "two-way",
        Key::Durable,
    ))
}

fn plan_acquire(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    exclusive_file(params)?;
    let session_id = required(params, "session_id")?;
    let paths = string_list(params, "paths", true)?;
    let ttl_ms = ttl(params)?;
    let command = Command::Admit {
        session_id,
        paths,
        ttl_ms,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Acquire,
        "two-way",
        Key::Durable,
    ))
}

fn plan_release(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    let lease_id = required(params, "lease_id")?;
    let command = Command::Complete {
        session_id,
        lease_id,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Release,
        "two-way",
        Key::Durable,
    ))
}

fn plan_lease_list(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = optional_string(params, "session_id")?;
    Ok(read_call(
        id,
        notify,
        params,
        Command::Status,
        Shape::LeaseList { session_id },
    ))
}

fn plan_handoff(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    let text = required(params, "text")?;
    let paths = string_list(params, "paths", false)?;
    let command = Command::Handoff {
        session_id,
        text,
        paths,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::HandoffCreate,
        "two-way",
        Key::Durable,
    ))
}

fn plan_handoff_list(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let workspace_id = optional_string(params, "workspace_id")?;
    Ok(read_call(
        id,
        notify,
        params,
        Command::Status,
        Shape::HandoffList { workspace_id },
    ))
}

fn plan_verify(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let workspace_id = required(params, "workspace_id")?;
    let name = required(params, "name")?;
    let tree_oid = required(params, "tree_oid")?;
    let door = door_of(params)?;
    let command = Command::LandingReadiness {
        workspace_id,
        name,
        tree_oid,
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Verify,
        door,
        Key::Read,
    ))
}

fn plan_gate_status(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let workspace_id = required(params, "workspace_id")?;
    let tree_oid = optional_string(params, "tree_oid")?;
    let door = door_of(params)?;
    let command = Command::CheckStatus {
        workspace_id,
        tree_oid: tree_oid.clone(),
    };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::GateStatus { tree_oid },
        door,
        Key::Read,
    ))
}

fn plan_snapshot(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let root = optional_string(params, "root")?;
    let from_ms = number_or(params, "from_ms", 0)?;
    let command = Command::StateSummary { root, from_ms };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Snapshot,
        "two-way",
        Key::Read,
    ))
}

fn plan_poll(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let after = number_or(params, "after_seq", 0)?;
    let limit = u32::try_from(limit_of(params, 50)?).map_err(|_| "limit must be from 1 to 200.")?;
    let command = Command::Events { after, limit };
    Ok(make_call(
        id,
        notify,
        params,
        command,
        Shape::Poll { after },
        "two-way",
        Key::Read,
    ))
}

fn plan_subscribe(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let after = optional_u64(params, "after_seq")?;
    Ok(Action::Subscribe(Subscribe {
        id: id.clone(),
        after,
        notify,
    }))
}

fn read_call(id: &Value, notify: bool, params: &Value, command: Command, shape: Shape) -> Action {
    make_call(id, notify, params, command, shape, "two-way", Key::Read)
}

fn make_call(
    id: &Value,
    notify: bool,
    params: &Value,
    command: Command,
    shape: Shape,
    door: &str,
    key: Key,
) -> Action {
    let (request_id, explicit_request_id) = match request_key(params, key) {
        Ok(pair) => pair,
        Err(_) if notify => return Action::Silent,
        Err(summary) => return Action::Reply(invalid_params(id, summary)),
    };
    Action::Call(Call {
        id: id.clone(),
        request_id,
        explicit_request_id,
        command: Box::new(command),
        shape,
        door: door.to_string(),
        notify,
    })
}

fn request_key(params: &Value, key: Key) -> Result<(String, bool), &'static str> {
    if let Some(raw) = params.get("request_id") {
        let Some(text) = raw.as_str() else {
            return Err("request_id must be a string.");
        };
        if validate_request_id(text).is_err() {
            return Err(
                "request_id must be 1 to 128 ASCII letters, digits, dots, underscores or hyphens.",
            );
        }
        return Ok((text.to_string(), true));
    }
    if matches!(key, Key::Durable) {
        return Err("A mutation requires request_id so a retry is the same operation.");
    }
    Ok((read_identity(), false))
}

fn read_identity() -> String {
    let next = READ_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("wcp.read.{}.{}", std::process::id(), next)
}

fn rpc2(frame: &Value) -> bool {
    frame.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
        && frame.get("method").is_some_and(Value::is_string)
}

fn request_id_value(frame: &Value) -> Result<Option<Value>, ()> {
    match frame.get("id") {
        None => Ok(None),
        Some(id @ (Value::Null | Value::String(_) | Value::Number(_))) => Ok(Some(id.clone())),
        Some(_) => Err(()),
    }
}

fn usable_id(frame: &Value) -> Value {
    match frame.get("id") {
        Some(id @ (Value::Null | Value::String(_) | Value::Number(_))) => id.clone(),
        _ => Value::Null,
    }
}

fn reply_or_silent(id: Option<Value>, reply: Value) -> Action {
    if id.is_some() {
        Action::Reply(reply)
    } else {
        Action::Silent
    }
}

fn params_of(frame: &Value) -> Result<Value, ()> {
    match frame.get("params") {
        None => Ok(json!({})),
        Some(Value::Object(map)) => Ok(Value::Object(map.clone())),
        Some(_) => Err(()),
    }
}

fn required(params: &Value, key: &str) -> Result<String, &'static str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or("A required string parameter is missing.")
}

fn optional_string(params: &Value, key: &str) -> Result<Option<String>, &'static str> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err("A string parameter has the wrong type."),
    }
}

fn string_list(
    params: &Value,
    key: &str,
    required_list: bool,
) -> Result<Vec<String>, &'static str> {
    match params.get(key) {
        None if !required_list => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut paths = Vec::new();
            for item in items {
                let Some(path) = item.as_str() else {
                    return Err("A path list contains a value that is not a string.");
                };
                paths.push(path.to_string());
            }
            Ok(paths)
        }
        _ => Err("A path list is missing or has the wrong type."),
    }
}

fn flag(params: &Value, key: &str) -> Result<bool, &'static str> {
    match params.get(key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err("A boolean parameter has the wrong type."),
    }
}

fn ttl(params: &Value) -> Result<u64, &'static str> {
    match params.get("ttl_ms") {
        None => Ok(5_000),
        Some(Value::Number(number)) => match number.as_u64() {
            Some(ms) if (1..=60_000).contains(&ms) => Ok(ms),
            _ => Err("ttl_ms must be from 1 to 60000."),
        },
        Some(_) => Err("ttl_ms must be a number."),
    }
}

fn number_or(params: &Value, key: &str, default: u64) -> Result<u64, &'static str> {
    match params.get(key) {
        None => Ok(default),
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or("A numeric parameter is out of range."),
        Some(_) => Err("A numeric parameter has the wrong type."),
    }
}

fn optional_u64(params: &Value, key: &str) -> Result<Option<u64>, &'static str> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .map(Some)
            .ok_or("A numeric parameter is out of range."),
        Some(_) => Err("A numeric parameter has the wrong type."),
    }
}

fn limit_of(params: &Value, default: u64) -> Result<u64, &'static str> {
    let limit = number_or(params, "limit", default)?;
    if (1..=200).contains(&limit) {
        Ok(limit)
    } else {
        Err("limit must be from 1 to 200.")
    }
}

fn door_of(params: &Value) -> Result<&'static str, &'static str> {
    match params.get("door") {
        None => Ok("two-way"),
        Some(Value::String(text)) if text == "two-way" => Ok("two-way"),
        Some(Value::String(text)) if text == "one-way" => Ok("one-way"),
        Some(Value::String(_)) => Err("door must be two-way or one-way."),
        Some(_) => Err("door must be a string."),
    }
}

fn exclusive_file(params: &Value) -> Result<(), &'static str> {
    match params.get("kind") {
        None => {}
        Some(Value::String(kind)) if kind == "file" => {}
        Some(Value::String(_)) => return Err("Task and build leases stay planned."),
        Some(_) => return Err("kind must be a string."),
    }
    match params.get("mode") {
        None => {}
        Some(Value::String(mode)) if mode == "exclusive" => {}
        Some(Value::String(_)) => return Err("Shared leases stay planned."),
        Some(_) => return Err("mode must be a string."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_uses_the_typed_envelope_for_absent_and_null_ids() {
        let absent = json!({
            "jsonrpc": "2.0",
            "method": "wcp/initialize",
            "extra": true,
            "params": {"protocolVersion": "0.1", "extra": []}
        });
        let (batch, actions) = plan_frame(&absent);
        assert!(!batch);
        assert!(matches!(actions.as_slice(), [Action::Silent]));

        let null_id = json!({
            "jsonrpc": "2.0",
            "id": null,
            "method": "wcp/initialize",
            "extra": true,
            "params": {"protocolVersion": "0.1"}
        });
        let (_, actions) = plan_frame(&null_id);
        assert!(matches!(actions.as_slice(), [Action::Discover(_)]));
        assert_eq!(planned_reply_ids(&actions), vec![Value::Null]);

        let mixed = json!([
            {
                "jsonrpc": "2.0",
                "method": "wcp/initialize",
                "extra": {"kept": true},
                "params": {"protocolVersion": "0.1"}
            },
            {
                "jsonrpc": "2.0",
                "id": "batch",
                "method": "wcp/initialize",
                "trace": 1,
                "params": {"protocolVersion": "0.1"}
            }
        ]);
        let (batch, actions) = plan_frame(&mixed);
        assert!(batch);
        assert!(matches!(
            actions.as_slice(),
            [Action::Silent, Action::Discover(_)]
        ));
        assert_eq!(planned_reply_ids(&actions), vec![json!("batch")]);
    }
}
