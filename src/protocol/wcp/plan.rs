use super::format::{invalid_params, invalid_request_id, method_not_found};
use langspan_core::{Command, validate_request_id};
use serde_json::{Value, json};

pub(crate) struct Call {
    pub id: Value,
    pub request_id: String,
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
    match value {
        Value::Array(items) if items.is_empty() => Planned::Work {
            batch: false,
            actions: vec![Action::Reply(invalid_request_id(&Value::Null))],
        },
        Value::Array(items) => Planned::Work {
            batch: true,
            actions: items.iter().map(plan_value).collect(),
        },
        other => Planned::Work {
            batch: false,
            actions: vec![plan_value(&other)],
        },
    }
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
        return if id.is_none() {
            Action::Silent
        } else {
            Action::Discover(value.clone())
        };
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
            "sessions/list",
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
        "notifications/initialized" => Ok(Action::Reply(super::format::failure(
            id,
            -32600,
            "INVALID_REQUEST",
            "notifications/initialized is a notification.",
            "two-way",
            json!({}),
            None,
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
        "sessions/register",
        params,
        command,
        Shape::Register,
        "two-way",
    ))
}

fn plan_show(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = required(params, "session_id")?;
    Ok(read_call(
        id,
        notify,
        "sessions/show",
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
        "sessions/end",
        params,
        command,
        Shape::SessionEnd,
        "two-way",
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
        "leases/acquire",
        params,
        command,
        Shape::Acquire,
        "two-way",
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
        "leases/release",
        params,
        command,
        Shape::Release,
        "two-way",
    ))
}

fn plan_lease_list(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let session_id = optional_string(params, "session_id")?;
    Ok(read_call(
        id,
        notify,
        "leases/list",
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
        "handoffs/create",
        params,
        command,
        Shape::HandoffCreate,
        "two-way",
    ))
}

fn plan_handoff_list(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let workspace_id = optional_string(params, "workspace_id")?;
    Ok(read_call(
        id,
        notify,
        "handoffs/list",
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
        "gates/verify",
        params,
        command,
        Shape::Verify,
        door,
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
        "gates/status",
        params,
        command,
        Shape::GateStatus { tree_oid },
        door,
    ))
}

fn plan_snapshot(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let root = optional_string(params, "root")?;
    let from_ms = number_or(params, "from_ms", 0)?;
    let command = Command::StateSummary { root, from_ms };
    Ok(make_call(
        id,
        notify,
        "state/snapshot",
        params,
        command,
        Shape::Snapshot,
        "two-way",
    ))
}

fn plan_poll(id: &Value, notify: bool, params: &Value) -> Result<Action, &'static str> {
    let after = number_or(params, "after_seq", 0)?;
    let limit = u32::try_from(limit_of(params, 50)?).map_err(|_| "limit must be from 1 to 200.")?;
    let command = Command::Events { after, limit };
    Ok(make_call(
        id,
        notify,
        "notifications/poll",
        params,
        command,
        Shape::Poll { after },
        "two-way",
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

fn read_call(
    id: &Value,
    notify: bool,
    method: &str,
    params: &Value,
    command: Command,
    shape: Shape,
) -> Action {
    make_call(id, notify, method, params, command, shape, "two-way")
}

fn make_call(
    id: &Value,
    notify: bool,
    method: &str,
    params: &Value,
    command: Command,
    shape: Shape,
    door: &str,
) -> Action {
    let request_id = match request_key(method, id, params) {
        Ok(request_id) => request_id,
        Err(_) if notify => return Action::Silent,
        Err(summary) => return Action::Reply(invalid_params(id, summary)),
    };
    Action::Call(Call {
        id: id.clone(),
        request_id,
        command: Box::new(command),
        shape,
        door: door.to_string(),
        notify,
    })
}

fn request_key(method: &str, id: &Value, params: &Value) -> Result<String, &'static str> {
    if let Some(raw) = params.get("request_id") {
        let Some(text) = raw.as_str() else {
            return Err("request_id must be a string.");
        };
        if validate_request_id(text).is_err() {
            return Err(
                "request_id must be 1 to 128 ASCII letters, digits, dots, underscores or hyphens.",
            );
        }
        return Ok(text.to_string());
    }
    derive(method, id).map_err(|()| "The request id cannot be used as a coordinator request id.")
}

fn derive(method: &str, id: &Value) -> Result<String, ()> {
    let rendered = match id {
        Value::Null => "null".to_string(),
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return Err(()),
    };
    let mut built = String::from("wcp");
    for part in [method, rendered.as_str()] {
        built.push('-');
        push_token(&mut built, part);
    }
    let mut trimmed = String::new();
    for ch in built.chars() {
        if trimmed.len() + ch.len_utf8() > 128 {
            break;
        }
        trimmed.push(ch);
    }
    validate_request_id(&trimmed).map_err(|_| ())?;
    Ok(trimmed)
}

fn push_token(out: &mut String, text: &str) {
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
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
    match params.get("door").and_then(Value::as_str) {
        None | Some("two-way") => Ok("two-way"),
        Some("one-way") => Ok("one-way"),
        Some(_) => Err("door must be two-way or one-way."),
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
