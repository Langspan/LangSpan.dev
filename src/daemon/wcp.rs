use crate::protocol::encode;
use langspan_core::wcp::{ErrorKind, Frame, Id, failure, success};
use serde_json::Value;
use std::{
    io::{BufRead, Read, Write},
    path::Path,
    time::{Duration, Instant},
};

fn invalid_request() -> Vec<u8> {
    encode(&failure(Id::Null, ErrorKind::InvalidRequest)).expect("fixed invalid-request frame fits")
}

pub(super) fn answer(frame: &Value, semantic_blocking: bool) -> Vec<u8> {
    match Frame::parse(frame) {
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

fn forward(state: &Path, mut frame: Value) -> Result<Vec<u8>, crate::Error> {
    let id = match Frame::parse(&frame) {
        Frame::Invalid => return Ok(invalid_request()),
        Frame::Notification => return Ok(Vec::new()),
        Frame::Request { id, .. } => id,
    };
    if let Some(object) = frame.as_object_mut() {
        object.retain(|key, _| matches!(key.as_str(), "jsonrpc" | "method" | "params" | "id"));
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
    encode(&failure(id, ErrorKind::Internal))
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
            Err(_) => encode(&failure(Id::Null, ErrorKind::Parse))?,
        };
        output.write_all(&reply)?;
        output.flush()?;
    }
}
