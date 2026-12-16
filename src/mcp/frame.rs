//! Holding each tool result to one frame: the encoded size, the cut pages
//! and their notes, and the error that replaces an answer too large to send.

use langspan_core::{History, Outcome, Recall};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use super::{HISTORY_LABEL, RECALL_LABEL};
use crate::protocol::{MAX_FRAME_BYTES, Response};

/// Room left in one frame for the JSON-RPC envelope around a tool result:
/// `{"jsonrpc":"2.0","id":…,"result":…}` and the newline.
pub const ENVELOPE_ROOM_BYTES: usize = 512;

/// The start of the note a tool result carries, after its JSON text, when
/// the page in it was cut to fit one frame. The rest of the note says how
/// much was left out and how to read the rest.
pub const CUT_NOTE: &str = "LangSpan cut this page to fit one MCP reply";

/// The most bytes one tool result may take: a frame, less room for the
/// JSON-RPC envelope around it.
pub(super) const REPLY_BYTES: usize = MAX_FRAME_BYTES - ENVELOPE_ROOM_BYTES;

/// Bytes `result` takes as the adapter sends it.
pub(super) fn encoded_len(result: &CallToolResult) -> usize {
    serde_json::to_vec(result).map_or(usize::MAX, |bytes| bytes.len())
}

/// Whether `result`, as the adapter sends it, leaves `ENVELOPE_ROOM_BYTES`
/// of one frame. The one measure every tool's reply is held to.
pub fn fits_one_frame(result: &CallToolResult) -> bool {
    encoded_len(result) <= REPLY_BYTES
}

const SEMANTIC_CONFLICT_CODE: i32 = -32005;
const SEMANTIC_CONFLICT_MESSAGE: &str = "SEMANTIC_CONFLICT";

/// The tool result carrying a daemon response, as structured content and as
/// its JSON text.
pub(super) fn tool_result(response: Response) -> Result<CallToolResult, ErrorData> {
    if let Outcome::SemanticConflict {
        semantic_status,
        holder_session_id,
        symbol,
        edge,
        requested_scope,
        holder_scope,
        retry_after_ms,
        summary,
    } = response.outcome
    {
        return Err(ErrorData::new(
            rmcp::model::ErrorCode(SEMANTIC_CONFLICT_CODE),
            SEMANTIC_CONFLICT_MESSAGE,
            Some(json!({
                "request_id": response.request_id,
                "replayed": response.replayed,
                "structured": {
                    "holder_session_id": holder_session_id,
                    "symbol": symbol,
                    "edge": edge,
                    "requestedScope": requested_scope,
                    "holderScope": holder_scope,
                    "retry_after_ms": retry_after_ms,
                    "semantic_status": semantic_status,
                },
                "summary": summary,
            })),
        ));
    }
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

/// `result` with `note` as a last text block, when there is one. The JSON
/// text stays the first block, so the structured answer is unchanged.
pub(super) fn with_note(mut result: CallToolResult, note: Option<String>) -> CallToolResult {
    if let Some(note) = note {
        result.content.push(ContentBlock::text(note));
    }
    result
}

/// The daemon response as a tool result within one frame. The daemon keeps
/// each answer within 48 KiB, but the result carries it twice, the second
/// time as a JSON string that escapes every quotation mark and backslash
/// again, so text full of them can need three times the bytes. A page that
/// does not fit is cut, by the tool's own rule, to the most that fits, and
/// says so in a note naming how to read the rest. Anything else that does
/// not fit is replaced by `within_one_frame`'s error.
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
        Outcome::Events { events } => fitting_prefix(events, |events| {
            let note = continue_after(events.last(), events.len(), "langspan_events");
            Ok(with_note(
                tool_result(with(Outcome::Events {
                    events: events.to_vec(),
                }))?,
                note,
            ))
        })?,
        Outcome::Changes { events, scan } => fitting_prefix(events, |events| {
            let note = continue_after(events.last(), events.len(), "langspan_changes");
            Ok(with_note(
                tool_result(with(Outcome::Changes {
                    events: events.to_vec(),
                    scan: scan.clone(),
                }))?,
                note,
            ))
        })?,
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
        Outcome::Recap { recap } => {
            let render = |recap: &langspan_core::Recap| {
                tool_result(with(Outcome::Recap {
                    recap: recap.clone(),
                }))
                .map(|result| {
                    with_note(
                        result,
                        Some(format!(
                            "{CUT_NOTE}: omitted_items counts what was left out. \
                             Every record is in langspan_status with all."
                        )),
                    )
                })
            };
            let mut recap = recap.clone();
            recap.shrink_until(|recap| render(recap).is_ok_and(|result| fits_one_frame(&result)));
            Some(render(&recap)?)
        }
        _ => None,
    };
    Ok(within_one_frame(cut.unwrap_or(whole), &request_id))
}

/// The note for a page of sequenced events cut to `count`, continuing after
/// the last of them.
fn continue_after(
    last: Option<&langspan_core::RecordedEvent>,
    count: usize,
    tool: &str,
) -> Option<String> {
    last.map(|last| {
        format!(
            "{CUT_NOTE}: {count} events, fewer than the CLI's page. For the rest, \
             call {tool} again with after {}.",
            last.seq
        )
    })
}

/// The result of the longest non-empty prefix of `items` whose result fits
/// one frame, found by halving; `None` when not even one item fits. Fitting
/// grows no easier with more items, so the search is exact.
pub(super) fn fitting_prefix<T>(
    items: &[T],
    render: impl Fn(&[T]) -> Result<CallToolResult, ErrorData>,
) -> Result<Option<CallToolResult>, ErrorData> {
    let (mut low, mut high) = (0, items.len());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if fits_one_frame(&render(&items[..middle])?) {
            low = middle;
        } else {
            high = middle;
        }
    }
    if low == 0 {
        return Ok(None);
    }
    render(&items[..low]).map(Some)
}

/// `result` if it fits one frame. Otherwise an error that does, saying how
/// large it was, what the operation reported (its `exit_code` and outcome
/// type, so a finished mutation is not mistaken for a failed one) and how to
/// read the whole answer instead.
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

/// The recall tool's result: the label, then the response. The daemon keeps
/// a recall within its own frame, but this result carries it twice, once as
/// a JSON string that escapes every quotation mark and backslash again, so
/// notes full of them can need more than twice the bytes. The last notes are
/// dropped, and the recall marked truncated, until the result passes the
/// shared bound, `fits_one_frame`.
pub(super) fn recall_result(response: Response) -> Result<CallToolResult, ErrorData> {
    let request_id = response.request_id.clone();
    let Outcome::Recall { recall } = &response.outcome else {
        return labelled(response, RECALL_LABEL)
            .map(|result| within_one_frame(result, &request_id));
    };
    let with = |recall: &Recall| {
        response.with_outcome(Outcome::Recall {
            recall: recall.clone(),
        })
    };
    let mut found = recall.clone();
    found.shrink_until(|recall| {
        labelled(with(recall), RECALL_LABEL).is_ok_and(|result| fits_one_frame(&result))
    });
    labelled(with(&found), RECALL_LABEL).map(|result| within_one_frame(result, &request_id))
}

/// The history tool's result, held to one frame as the recall's is: the
/// oldest entries are dropped, a whole event's at a time, and the history
/// marked truncated with a `next_seq`, until the result passes
/// `fits_one_frame`.
pub(super) fn history_result(response: Response) -> Result<CallToolResult, ErrorData> {
    let request_id = response.request_id.clone();
    let Outcome::History { history } = &response.outcome else {
        return labelled(response, HISTORY_LABEL)
            .map(|result| within_one_frame(result, &request_id));
    };
    let with = |history: &History| {
        response.with_outcome(Outcome::History {
            history: history.clone(),
        })
    };
    let mut found = history.clone();
    found.shrink_until(|history| {
        labelled(with(history), HISTORY_LABEL).is_ok_and(|result| fits_one_frame(&result))
    });
    labelled(with(&found), HISTORY_LABEL).map(|result| within_one_frame(result, &request_id))
}

/// A read's tool result with `label` placed first, unless it is an error.
pub(super) fn labelled(
    response: Response,
    label: &'static str,
) -> Result<CallToolResult, ErrorData> {
    tool_result(response).map(|mut result| {
        if result.is_error != Some(true) {
            result.content.insert(0, ContentBlock::text(label));
        }
        result
    })
}

/// Maximum prefix bytes kept when a single doctor finding exceeds one frame.
const OVERSIZED_DOCTOR_DETAIL_BYTES: usize = 512;

/// Prefix of `text` up to `max_bytes`, ending on a UTF-8 character boundary.
fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or("")
}

/// The `langspan_doctor` tool result, held to one frame (issue #990).
///
/// When `offset` is 0 and the full findings fit in one frame, returns the
/// exact `findings_json` shape (plus `exit_code` and `request_id`). When the
/// reply exceeds one frame or `offset > 0`, findings are ordered stably with
/// actionable problems first (non-workspace problems, then workspace
/// problems, then `ok` findings), cut to the longest prefix that fits
/// `REPLY_BYTES`, and paired with `total_findings`, `offset`,
/// `omitted_findings`, `next_offset` and a `CUT_NOTE` naming both `offset`
/// and `langspan doctor --json`. If the single finding at `offset` exceeds
/// one frame on its own, returns a bounded summary of it with a forward
/// cursor (`offset + 1`) and CLI recovery so later findings stay reachable.
pub(super) fn doctor_reply(
    found: Result<Result<Vec<(bool, String)>, crate::Error>, tokio::task::JoinError>,
    offset: usize,
    request_id: &str,
    findings_json: fn(&[(bool, String)]) -> serde_json::Value,
) -> CallToolResult {
    let findings = match found {
        Ok(Ok(findings)) => findings,
        Ok(Err(error)) => {
            return CallToolResult::structured_error(json!({
                "type": "adapter_error",
                "code": "doctor_failed",
                "request_id": request_id,
                "message": format!("{error}. Nothing was changed."),
            }));
        }
        Err(error) => {
            return CallToolResult::structured_error(json!({
                "type": "adapter_error",
                "code": "doctor_task_failed",
                "request_id": request_id,
                "message": format!("The task failed: {error}."),
            }));
        }
    };
    doctor_result(&findings, offset, request_id, findings_json)
}

fn doctor_result(
    findings: &[(bool, String)],
    offset: usize,
    request_id: &str,
    findings_json: fn(&[(bool, String)]) -> serde_json::Value,
) -> CallToolResult {
    let total = findings.len();
    let problems = findings.iter().filter(|(ok, _)| !ok).count();
    let exit_code = u8::from(problems > 0);
    if offset == 0 {
        let mut whole = findings_json(findings);
        if let Some(object) = whole.as_object_mut() {
            object.insert("exit_code".into(), json!(exit_code));
            object.insert("request_id".into(), json!(request_id));
        }
        let whole = CallToolResult::structured(whole);
        if fits_one_frame(&whole) {
            return whole;
        }
    }
    let mut ordered: Vec<&(bool, String)> = Vec::with_capacity(total);
    ordered.extend(
        findings
            .iter()
            .filter(|(ok, detail)| !ok && !detail.starts_with("Workspace ")),
    );
    ordered.extend(
        findings
            .iter()
            .filter(|(ok, detail)| !ok && detail.starts_with("Workspace ")),
    );
    ordered.extend(findings.iter().filter(|(ok, _)| *ok));

    let rest = ordered.get(offset..).unwrap_or(&[]);
    let render = |page: &[&(bool, String)]| -> CallToolResult {
        let shown = page.len();
        let next = offset.saturating_add(shown);
        let omitted = total.saturating_sub(next);
        let items: Vec<serde_json::Value> = page
            .iter()
            .map(|(ok, detail)| json!({"ok": ok, "detail": detail}))
            .collect();
        let mut body = serde_json::Map::new();
        body.insert("problems".into(), json!(problems));
        body.insert("findings".into(), json!(items));
        body.insert("total_findings".into(), json!(total));
        body.insert("offset".into(), json!(offset));
        let note = if omitted > 0 {
            body.insert("omitted_findings".into(), json!(omitted));
            body.insert("next_offset".into(), json!(next));
            Some(format!(
                "{CUT_NOTE}: {shown} of {total} findings ({omitted} omitted, actionable problems \
                 first). For the rest, call langspan_doctor again with offset {next}, or run \
                 `langspan doctor --json`."
            ))
        } else {
            None
        };
        body.insert("exit_code".into(), json!(exit_code));
        body.insert("request_id".into(), json!(request_id));
        with_note(
            CallToolResult::structured(serde_json::Value::Object(body)),
            note,
        )
    };
    let whole_rest = render(rest);
    if fits_one_frame(&whole_rest) {
        return whole_rest;
    }
    match fitting_prefix(rest, |page| Ok(render(page))) {
        Ok(Some(page)) => page,
        Ok(None) | Err(_) => match rest.first() {
            Some((ok, detail)) => {
                let prefix = truncate_utf8(detail, OVERSIZED_DOCTOR_DETAIL_BYTES);
                let summary = format!(
                    "{prefix}… (truncated from {} bytes; run `langspan doctor --json` for the \
                     full finding)",
                    detail.len()
                );
                let next = offset.saturating_add(1);
                let omitted = total.saturating_sub(next);
                let mut body = serde_json::Map::new();
                body.insert("problems".into(), json!(problems));
                body.insert(
                    "findings".into(),
                    json!([{"ok": ok, "detail": summary, "truncated": true}]),
                );
                body.insert("total_findings".into(), json!(total));
                body.insert("offset".into(), json!(offset));
                let note = if omitted > 0 {
                    body.insert("omitted_findings".into(), json!(omitted));
                    body.insert("next_offset".into(), json!(next));
                    format!(
                        "{CUT_NOTE}: finding {offset} exceeded one MCP frame and was shortened \
                         ({omitted} later finding(s) remain). Run `langspan doctor --json` for \
                         the full finding, or call langspan_doctor again with offset {next}."
                    )
                } else {
                    format!(
                        "{CUT_NOTE}: finding {offset} exceeded one MCP frame and was shortened. \
                         Run `langspan doctor --json` for the full finding."
                    )
                };
                body.insert("exit_code".into(), json!(exit_code));
                body.insert("request_id".into(), json!(request_id));
                within_one_frame(
                    with_note(
                        CallToolResult::structured(serde_json::Value::Object(body)),
                        Some(note),
                    ),
                    request_id,
                )
            }
            None => within_one_frame(whole_rest, request_id),
        },
    }
}

#[cfg(test)]
#[path = "../../tests/properties/mcp_frame.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_findings_json(findings: &[(bool, String)]) -> serde_json::Value {
        let problems = findings.iter().filter(|(ok, _)| !ok).count();
        let items: Vec<serde_json::Value> = findings
            .iter()
            .map(|(ok, detail)| json!({"ok": ok, "detail": detail}))
            .collect();
        json!({"problems": problems, "findings": items})
    }

    #[test]
    fn oversized_single_doctor_finding_returns_bounded_summary_and_forward_cursor() {
        let huge = format!("{}é{}", "x".repeat(511), "\"\\".repeat(20_000));
        let findings = vec![
            (true, "Coordinator reachable.".into()),
            (false, "first actionable problem".into()),
            (false, huge),
            (true, "trailing ok finding".into()),
        ];

        let p1 = doctor_result(&findings, 0, "read", sample_findings_json);
        assert!(fits_one_frame(&p1));
        assert_eq!(p1.is_error, Some(false));
        let s1 = p1.structured_content.as_ref().unwrap();
        assert_eq!(s1["problems"], json!(2));
        assert_eq!(s1["exit_code"], json!(1));
        assert_eq!(s1["findings"].as_array().unwrap().len(), 1);
        assert_eq!(
            s1["findings"][0]["detail"],
            json!("first actionable problem")
        );
        assert_eq!(s1["next_offset"], json!(1));

        let p2 = doctor_result(&findings, 1, "read", sample_findings_json);
        assert!(fits_one_frame(&p2));
        assert_eq!(p2.is_error, Some(false));
        let s2 = p2.structured_content.as_ref().unwrap();
        assert_eq!(s2["problems"], json!(2));
        assert_eq!(s2["exit_code"], json!(1));
        assert_eq!(s2["offset"], json!(1));
        assert_eq!(s2["next_offset"], json!(2));
        assert_eq!(s2["omitted_findings"], json!(2));
        let item = &s2["findings"][0];
        assert_eq!(item["ok"], json!(false));
        assert_eq!(item["truncated"], json!(true));
        let detail = item["detail"].as_str().unwrap();
        assert!(detail.contains("langspan doctor --json"), "{detail}");
        let note = p2
            .content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .find(|t| t.starts_with(CUT_NOTE))
            .expect("cut note on oversized finding");
        assert!(note.contains("offset 2"), "{note}");
        assert!(note.contains("langspan doctor --json"), "{note}");

        let p3 = doctor_result(&findings, 2, "read", sample_findings_json);
        assert!(fits_one_frame(&p3));
        assert_eq!(p3.is_error, Some(false));
        let s3 = p3.structured_content.as_ref().unwrap();
        assert!(s3.get("next_offset").is_none(), "{s3}");
        assert!(s3.get("omitted_findings").is_none(), "{s3}");
        let rest: Vec<&str> = s3["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["detail"].as_str().unwrap())
            .collect();
        assert_eq!(rest, vec!["Coordinator reachable.", "trailing ok finding"]);
    }

    #[test]
    fn small_doctor_reply_reuses_findings_json_shape_unchanged() {
        let findings = vec![(true, "Coordinator reachable.".into())];
        let reply = doctor_result(&findings, 0, "read", sample_findings_json);
        assert!(fits_one_frame(&reply));
        let body = reply.structured_content.as_ref().unwrap();
        assert_eq!(body["problems"], json!(0));
        assert_eq!(body["exit_code"], json!(0));
        assert!(body.get("offset").is_none());
        assert!(body.get("total_findings").is_none());
        assert!(body.get("next_offset").is_none());
        assert!(body.get("omitted_findings").is_none());
    }

    #[test]
    fn conflict_mcp_reply_carries_retry_after_ms_hint() {
        let response = Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "admit-conflict".into(),
            replayed: false,
            generation: 1,
            lease_valid: None,
            outcome: Outcome::Conflict {
                semantic_status: None,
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

    #[test]
    fn semantic_conflict_maps_to_json_rpc_32005_error() {
        let response = Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "admit-semantic".into(),
            replayed: false,
            generation: 1,
            lease_valid: None,
            outcome: Outcome::SemanticConflict {
                semantic_status: None,
                holder_session_id: "claude-code.alice".into(),
                symbol: "Clock".into(),
                edge: langspan_core::SemanticEdge {
                    relation: "uses".into(),
                    symbol: "Clock".into(),
                    hops: 1,
                },
                requested_scope: "src/status.rs".into(),
                holder_scope: "src/core.rs".into(),
                retry_after_ms: 80,
                summary: "claude-code.alice holds exported symbol Clock in src/core.rs, which src/status.rs uses; retry after 80 ms or wait for release.".into(),
            },
        };
        let error =
            tool_result(response).expect_err("semantic_conflict must map to JSON-RPC -32005");
        assert_eq!(error.code, rmcp::model::ErrorCode(-32005));
        assert_eq!(error.message, "SEMANTIC_CONFLICT");
        let data = error.data.expect("structured semantic conflict data");
        assert_eq!(
            data["structured"]["holder_session_id"],
            json!("claude-code.alice")
        );
        assert_eq!(data["structured"]["symbol"], json!("Clock"));
        assert_eq!(
            data["structured"]["edge"],
            json!({"relation": "uses", "symbol": "Clock", "hops": 1})
        );
        assert_eq!(data["structured"]["requestedScope"], json!("src/status.rs"));
        assert_eq!(data["structured"]["holderScope"], json!("src/core.rs"));
        assert_eq!(data["structured"]["retry_after_ms"], json!(80));
        assert_eq!(
            data["summary"],
            json!(
                "claude-code.alice holds exported symbol Clock in src/core.rs, which src/status.rs uses; retry after 80 ms or wait for release."
            )
        );
    }

    #[test]
    fn semantic_conflict_mcp_error_preserves_request_id_and_replay_status() {
        for (request_id, replayed) in [("admit-fresh", false), ("admit-replayed", true)] {
            let response = Response {
                version: crate::protocol::PROTOCOL_VERSION,
                request_id: request_id.into(),
                replayed,
                generation: 1,
                lease_valid: None,
                outcome: Outcome::SemanticConflict {
                    semantic_status: None,
                    holder_session_id: "claude-code.alice".into(),
                    symbol: "Clock".into(),
                    edge: langspan_core::SemanticEdge {
                        relation: "uses".into(),
                        symbol: "Clock".into(),
                        hops: 1,
                    },
                    requested_scope: "src/status.rs".into(),
                    holder_scope: "src/core.rs".into(),
                    retry_after_ms: 80,
                    summary: "claude-code.alice holds exported symbol Clock in src/core.rs, which src/status.rs uses; retry after 80 ms or wait for release.".into(),
                },
            };
            let error =
                tool_result(response).expect_err("semantic_conflict must map to JSON-RPC -32005");
            assert_eq!(error.code, rmcp::model::ErrorCode(-32005));
            let data = error.data.expect("structured semantic conflict data");
            assert_eq!(data["request_id"], json!(request_id));
            assert_eq!(data["replayed"], json!(replayed));
            assert_eq!(
                data["structured"]["holder_session_id"],
                json!("claude-code.alice")
            );
        }
    }
}
