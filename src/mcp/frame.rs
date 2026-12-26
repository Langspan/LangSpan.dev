use langspan_core::Outcome;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use crate::protocol::{MAX_FRAME_BYTES, Response};

pub const ENVELOPE_ROOM_BYTES: usize = 512;

pub const CUT_NOTE: &str = "LangSpan cut this page to fit one MCP reply";

pub(super) const REPLY_BYTES: usize = MAX_FRAME_BYTES - ENVELOPE_ROOM_BYTES;

pub(super) fn encoded_len(result: &CallToolResult) -> usize {
    serde_json::to_vec(result).map_or(usize::MAX, |bytes| bytes.len())
}

pub fn fits_one_frame(result: &CallToolResult) -> bool {
    encoded_len(result) <= REPLY_BYTES
}

pub(super) fn tool_result(response: Response) -> Result<CallToolResult, ErrorData> {
    let is_error = matches!(&response.outcome, Outcome::Error { .. });
    let is_conflict = matches!(&response.outcome, Outcome::Conflict { .. });
    let mut value = serde_json::to_value(response).map_err(|error| {
        ErrorData::internal_error(
            format!("Could not encode the daemon response: {error}"),
            None,
        )
    })?;
    if is_conflict
        && let Some(outcome) = value
            .get_mut("outcome")
            .and_then(serde_json::Value::as_object_mut)
    {
        outcome
            .entry("retry_after_ms")
            .or_insert_with(|| json!(langspan_core::DEFAULT_WAIT_MS));
    }
    Ok(if is_error {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    })
}

pub(super) fn with_note(mut result: CallToolResult, note: Option<String>) -> CallToolResult {
    if let Some(note) = note {
        result.content.push(ContentBlock::text(note));
    }
    result
}

pub(super) fn bounded_result(response: Response) -> Result<CallToolResult, ErrorData> {
    let request_id = response.request_id.clone();
    let whole = tool_result(response.clone())?;
    if fits_one_frame(&whole) {
        return Ok(whole);
    }
    let with = |outcome: Outcome| Response {
        outcome,
        ..response.clone()
    };
    let cut = match &response.outcome {
        Outcome::Status {
            state,
            summary: Some(summary),
        } => {
            let note = || {
                Some(format!(
                    "{CUT_NOTE}: summary counts and names what was left out. \
                     Every record is in langspan_status with all."
                ))
            };
            let render = |state: &langspan_core::State, summary: &langspan_core::StatusSummary| {
                tool_result(with(Outcome::Status {
                    state: state.clone(),
                    summary: Some(summary.clone()),
                }))
                .map(|result| with_note(result, note()))
            };
            let (mut state, mut summary) = (state.clone(), summary.clone());
            langspan_core::shrink_status(&mut state, &mut summary, |state, summary| {
                render(state, summary).is_ok_and(|result| fits_one_frame(&result))
            });
            Some(render(&state, &summary)?)
        }
        _ => None,
    };
    Ok(within_one_frame(cut.unwrap_or(whole), &request_id))
}

pub(super) fn within_one_frame(result: CallToolResult, request_id: &str) -> CallToolResult {
    if fits_one_frame(&result) {
        return result;
    }
    let bytes = encoded_len(&result);
    let value = result.structured_content.as_ref();
    let field = |name: &str| value.and_then(|value| value.get(name)).cloned();
    let outcome = value
        .and_then(|value| {
            value
                .pointer("/outcome/type")
                .or_else(|| value.get("result"))
        })
        .filter(|outcome| outcome.is_string())
        .cloned();
    CallToolResult::structured_error(json!({
        "type": "adapter_error",
        "code": "reply_too_large",
        "request_id": request_id,
        "bytes": bytes,
        "limit": REPLY_BYTES,
        "outcome": outcome,
        "exit_code": field("exit_code"),
        "message": format!(
            "The answer is {bytes} bytes as an MCP reply, more than one frame of \
             {REPLY_BYTES} holds, so it was not sent. The operation itself is not undone: \
             `outcome` and `exit_code` say how it ended. Ask for less (a smaller limit or a \
             narrower request), or run the same operation with the langspan CLI and --json, \
             which carries the answer once."
        ),
    }))
}

#[cfg(test)]
#[path = "../../tests/properties/mcp_frame.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflict_mcp_reply_carries_retry_after_ms_hint() {
        let response = Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "admit-conflict".into(),
            replayed: false,
            generation: 1,
            lease_valid: None,
            outcome: Outcome::Conflict {
                holders: vec![langspan_core::Conflict {
                    exclusive_files: false,
                    lease_id: "lease-1".into(),
                    session_id: "claude-code.alice".into(),
                    paths: vec!["src/api.rs".into()],
                    regions: Vec::new(),
                }],
            },
        };
        let reply = tool_result(response).expect("conflict stays a structured tool result");
        assert_eq!(reply.is_error, Some(false));
        let body = reply.structured_content.as_ref().unwrap();
        assert_eq!(
            body["outcome"]["retry_after_ms"],
            json!(langspan_core::DEFAULT_WAIT_MS)
        );
    }
}
