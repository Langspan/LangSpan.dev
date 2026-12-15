use crate::protocol::encode;
use langspan_core::wcp::{
    Capabilities, Conflicts, Discovery, Leases, Planned, Semantic, Support, Version,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    path::Path,
    time::{Duration, Instant},
};

const VERSION: &str = "0.1";

fn support(available: bool) -> Support {
    if available {
        Support::Built
    } else {
        Support::Planned
    }
}

fn capabilities(semantic_blocking: bool) -> Capabilities {
    let tools = crate::hosts::tool_names::TOOL_NAMES;
    let files = tools.contains(&"langspan_admit") && tools.contains(&"langspan_complete");
    Capabilities {
        leases: Leases {
            file: support(files),
            task: Planned::Planned,
            build: Planned::Planned,
        },
        handoffs: support(tools.contains(&"langspan_handoff")),
        gates: support(tools.contains(&"langspan_integrate_check")),
        events: support(tools.contains(&"langspan_events")),
        skills: support(!crate::hosts::SKILL_SOURCE.trim().is_empty()),
        conflicts: Conflicts {
            semantic: semantic_blocking.then(Semantic::direct_block),
        },
    }
}

fn payload(structured: Value, summary: &'static str) -> Value {
    json!({"structured":structured,"summary":summary,"door":"two-way"})
}

fn error(id: &Value, code: i32, message: &str, data: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":data}})
}

fn valid(frame: &Value) -> bool {
    frame.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
        && frame.get("method").is_some_and(Value::is_string)
        && frame
            .get("id")
            .is_none_or(|id| id.is_null() || id.is_string() || id.is_number())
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
    if !valid(frame) {
        return invalid_request();
    }
    let Some(id) = frame.get("id") else {
        return Vec::new();
    };
    let response = if frame.get("method").and_then(Value::as_str) != Some("wcp/initialize") {
        error(
            id,
            -32601,
            "METHOD_NOT_FOUND",
            payload(json!({}), "Unknown WCP method."),
        )
    } else {
        match frame
            .pointer("/params/protocolVersion")
            .and_then(Value::as_str)
        {
            None => error(
                id,
                -32602,
                "INVALID_PARAMS",
                payload(json!({}), "Supply protocolVersion as a string."),
            ),
            Some(VERSION) => json!({"jsonrpc":"2.0","id":id,"result":payload(
                json!(Discovery { protocol_version: Version::V01, capabilities: capabilities(semantic_blocking) }),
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
        && reply.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
        && reply.get("id") == frame.get("id")
        && (reply.get("result").is_some() ^ reply.get("error").is_some())
    {
        return Ok(bytes);
    }
    encode(&error(
        frame.get("id").unwrap_or(&Value::Null),
        -32603,
        "INTERNAL_ERROR",
        payload(json!({}), "The coordinator did not return a WCP reply."),
    ))
}

pub fn serve_stdio(
    state: &Path,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), crate::Error> {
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
