mod dispatch;
mod listen;

use crate::protocol::encode;
use langspan_core::wcp::{ErrorKind, Frame, Id, failure, success};
use serde_json::Value;
use std::path::Path;

pub(super) use listen::serve_socket;

fn parse(frame: &Value) -> Frame<serde_json::Number> {
    if !frame.is_object() {
        Frame::Invalid
    } else if frame.get("id").is_none() {
        Frame::notification(frame)
    } else {
        Frame::request(frame, frame.get("params").is_some_and(Value::is_object))
    }
}

fn invalid_request() -> Vec<u8> {
    let response = serde_json::json!(failure(
        Id::<serde_json::Number>::Null,
        ErrorKind::InvalidRequest
    ));
    format!("{response}\n").into_bytes()
}

pub(super) fn answer(frame: &Value, semantic_blocking: bool) -> Vec<u8> {
    match parse(frame) {
        Frame::Invalid => return invalid_request(),
        Frame::Notification => return Vec::new(),
        Frame::Request {
            id,
            discovery: Err(kind),
        } => encode(&failure(id, kind)),
        Frame::Request {
            id,
            discovery: Ok(()),
        } => encode(&success(
            id,
            langspan_core::wcp_discovery(
                crate::hosts::tool_names::TOOL_NAMES,
                !crate::hosts::SKILL_SOURCE.trim().is_empty(),
                semantic_blocking,
            ),
        )),
    }
    .unwrap_or_else(|_| invalid_request())
}

pub async fn serve_stdio(
    state: &Path,
    input: impl tokio::io::AsyncBufRead + Unpin + Send + 'static,
    output: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
) -> Result<(), crate::Error> {
    listen::stdio(state, input, output).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_extensions_and_explicit_null_ids_survive_discovery() {
        for id in [Value::Null, json!(u64::MAX), json!(-2.5), json!("client")] {
            let input = json!({"id":id, "jsonrpc":"2.0", "method":"wcp/initialize", "extra":true,
                "params":{"protocolVersion":"0.1", "extra":[]}
            });
            let Frame::Request {
                id: parsed,
                discovery: Ok(()),
            } = parse(&input)
            else {
                panic!("expected discovery request for {input}");
            };
            assert_eq!(serde_json::to_value(parsed).unwrap(), id);
        }
    }

    #[test]
    fn malformed_params_do_not_hide_the_method_or_turn_an_id_into_a_notification() {
        let mut input = json!({"jsonrpc":"2.0", "method":"future", "params":["0.1"]});
        assert!(matches!(parse(&input), Frame::Notification));
        input["id"] = json!(false);
        assert!(matches!(parse(&input), Frame::Invalid));
        input["id"] = Value::Null;
        assert!(matches!(
            parse(&input),
            Frame::Request {
                discovery: Err(ErrorKind::MethodNotFound),
                ..
            }
        ));
        input["method"] = json!("wcp/initialize");
        assert!(matches!(
            parse(&input),
            Frame::Request {
                discovery: Err(ErrorKind::InvalidParams),
                ..
            }
        ));
    }
}
