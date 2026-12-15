use crate::protocol::encode;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    time::{Duration, Instant},
};

const VERSION: &str = "0.1";

fn support(available: bool) -> &'static str {
    if available { "built" } else { "planned" }
}

fn capabilities(semantic_blocking: bool) -> Value {
    let tools = crate::mcp::TOOL_NAMES;
    let files = tools.contains(&"langspan_admit") && tools.contains(&"langspan_complete");
    let conflicts = if semantic_blocking {
        json!({"semantic":{"maxHops":1,"mode":"block"}})
    } else {
        json!({})
    };
    json!({
        "leases":{"file":support(files),"task":"planned","build":"planned"},
        "handoffs":support(tools.contains(&"langspan_handoff")),
        "gates":support(tools.contains(&"langspan_integrate_check")),
        "events":support(tools.contains(&"langspan_events")),
        "skills":support(crate::cli::task_skills::SKILLS.iter().any(|skill| !skill.body.is_empty())),
        "conflicts":conflicts
    })
}

fn payload(structured: Value, summary: &'static str) -> Value {
    json!({"structured":structured,"summary":summary,"door":"two-way"})
}

fn error(id: &Value, code: i32, message: &str, data: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":data}})
}

fn valid(frame: &Value) -> bool {
    let id = &frame["id"];
    frame["jsonrpc"] == "2.0"
        && frame["method"].is_string()
        && (id.is_null() || id.is_string() || id.is_number())
}

fn invalid_request() -> Vec<u8> {
    let response = error(
        &Value::Null,
        -32600,
        "INVALID_REQUEST",
        payload(json!({}), "Expected a JSON-RPC 2.0 request."),
    );
    format!("{response}\n").into_bytes()
}

pub(super) fn answer(frame: &Value, semantic_blocking: bool) -> Vec<u8> {
    let id = &frame["id"];
    let response = if !valid(frame) {
        return invalid_request();
    } else if frame.get("id").is_none() {
        return Vec::new();
    } else if frame["method"] != "wcp/initialize" {
        error(
            id,
            -32601,
            "METHOD_NOT_FOUND",
            payload(json!({}), "Unknown WCP method."),
        )
    } else {
        match frame["params"]["protocolVersion"].as_str() {
            None => error(
                id,
                -32602,
                "INVALID_PARAMS",
                payload(json!({}), "Supply protocolVersion as a string."),
            ),
            Some(VERSION) => json!({"jsonrpc":"2.0","id":id,"result":payload(
                json!({"protocolVersion":VERSION,"capabilities":capabilities(semantic_blocking)}),
                "The coordinator supports WCP 0.1.")}),
            Some(_) => error(
                id,
                -32004,
                "UNSUPPORTED_VERSION",
                payload(
                    json!({"protocolVersion":VERSION}),
                    "The coordinator supports WCP 0.1.",
                ),
            ),
        }
    };
    encode(&response).unwrap_or_else(|_| invalid_request())
}

fn forward(state: &Path, mut frame: Value) -> Result<Vec<u8>, crate::Error> {
    if valid(&frame)
        && frame.get("id").is_some()
        && let Some(object) = frame.as_object_mut()
    {
        object.retain(|key, _| matches!(key.as_str(), "jsonrpc" | "method" | "params" | "id"));
    } else {
        return Ok(answer(&frame, false));
    }
    let request = encode(&frame)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    if let Ok(bytes) = crate::ipc::client::exchange_frame(state, &request, deadline)
        && let Ok(reply) = serde_json::from_slice::<Value>(&bytes)
        && reply["jsonrpc"] == "2.0"
        && reply["id"] == frame["id"]
        && (reply.get("result").is_some() ^ reply.get("error").is_some())
    {
        return Ok(bytes);
    }
    encode(&error(
        &frame["id"],
        -32603,
        "INTERNAL_ERROR",
        payload(json!({}), "The coordinator did not return a WCP reply."),
    ))
}

pub fn serve_stdio(state: &Path) -> Result<(), crate::Error> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let limit = crate::protocol::MAX_FRAME_BYTES;
        if (&mut input)
            .take(limit as u64 + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.len() > limit || line.last() != Some(&b'\n') {
            return Err("expected a newline-terminated WCP frame of at most 64 KiB".into());
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(frame) => forward(state, frame)?,
            Err(_) => encode(&error(
                &Value::Null,
                -32700,
                "PARSE_ERROR",
                payload(json!({}), "Expected a JSON request."),
            ))?,
        };
        output.write_all(&reply)?;
        output.flush()?;
    }
}
