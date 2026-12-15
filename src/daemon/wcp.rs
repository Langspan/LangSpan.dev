mod dispatch;
mod listen;

use crate::protocol::encode;
use serde_json::{Value, json};
use std::path::Path;

pub(super) use listen::serve_socket;

const VERSION: &str = "0.1";

fn support(available: bool) -> &'static str {
    if available { "built" } else { "planned" }
}

fn capabilities(semantic_blocking: bool) -> Value {
    let tools = crate::hosts::tool_names::TOOL_NAMES;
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
        "skills":support(!crate::hosts::SKILL_SOURCE.trim().is_empty()),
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

pub async fn serve_stdio(
    state: &Path,
    input: impl tokio::io::AsyncBufRead + Unpin + Send + 'static,
    output: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
) -> Result<(), crate::Error> {
    listen::stdio(state, input, output).await
}
