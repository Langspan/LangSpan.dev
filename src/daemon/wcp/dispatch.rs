use super::super::connection::{self, Context};
use super::super::unix::{self, Job};
use crate::protocol::wcp::{self, Action, Call, Planned, Shape};
use crate::protocol::{Request, Response};
use langspan_core::{
    Applicability, CheckResult, CheckView, Command, DEFAULT_WAIT_MS, ErrorCode, LeaseStatus,
    Outcome, Recipient, State,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::{sync::oneshot, time::timeout};

pub(super) struct FrameOut {
    pub body: Body,
    pub follow: Option<Follow>,
}

pub(super) enum Body {
    Silent,
    Value(Value),
}

#[derive(Clone)]
pub(super) struct Follow {
    pub id: Value,
    pub after: u64,
    pub answered: bool,
}

pub(super) async fn run_frame(context: &Context, bytes: &[u8]) -> FrameOut {
    let Planned::Work { batch, actions } = wcp::plan_bytes(bytes) else {
        return FrameOut {
            body: Body::Value(wcp::parse_error()),
            follow: None,
        };
    };
    let limit = if batch {
        reply_budget(context, &actions)
    } else {
        usize::MAX
    };
    let mut replies = Vec::new();
    let mut follow = None;
    let mut reported = 0usize;
    for action in actions {
        let counts = reports_reply(&action);
        if counts && reported >= limit {
            continue;
        }
        match perform(context, action).await {
            Step::None => {}
            Step::Reply(value) => {
                replies.push(value);
                reported += usize::from(counts);
            }
            Step::Follow(next) => {
                let answered = next.reply.is_some();
                if let Some(value) = next.reply {
                    replies.push(value);
                }
                reported += usize::from(counts);
                follow = Some(Follow {
                    id: next.id,
                    after: next.after,
                    answered,
                });
            }
        }
    }
    let (body, follow) = bound_frame(body_of(batch, replies), follow);
    FrameOut { body, follow }
}

fn reply_budget(context: &Context, actions: &[Action]) -> usize {
    let mut kept = Vec::new();
    let mut count = 0usize;
    for action in actions {
        let Some(slot) = reserve_slot(context, action) else {
            continue;
        };
        kept.push(slot);
        if crate::protocol::encode(&Value::Array(kept.clone())).is_ok() {
            count += 1;
        } else {
            break;
        }
    }
    count
}

fn reserve_slot(context: &Context, action: &Action) -> Option<Value> {
    let slot = match action {
        Action::Call(call) if !call.notify => {
            wcp::reserved_budget(&call.id, &call.request_id, names_lease(&call.shape))
        }
        Action::Subscribe(sub) if !sub.notify => wcp::reserved_budget(&sub.id, "", false),
        Action::Reply(value) => value.clone(),
        Action::Discover(frame) => discover_value(context, frame),
        _ => return None,
    };
    if crate::protocol::encode(&slot).is_ok() {
        Some(slot)
    } else {
        Some(wcp::invalid_request())
    }
}

fn discover_value(context: &Context, frame: &Value) -> Value {
    match discover(context, frame) {
        Step::Reply(value) => value,
        _ => wcp::invalid_request(),
    }
}

fn names_lease(shape: &Shape) -> bool {
    matches!(shape, Shape::Acquire | Shape::Release)
}

fn reports_reply(action: &Action) -> bool {
    match action {
        Action::Call(call) => !call.notify,
        Action::Subscribe(sub) => !sub.notify,
        Action::Reply(_) | Action::Discover(_) => true,
        Action::Silent => false,
    }
}

fn bound_frame(body: Body, follow: Option<Follow>) -> (Body, Option<Follow>) {
    let Body::Value(value) = body else {
        return (body, follow);
    };
    let fitted = wcp::bound_reply(&value);
    let follow = follow.filter(|follow| follow_kept(&fitted, follow));
    (Body::Value(fitted), follow)
}

fn follow_kept(value: &Value, follow: &Follow) -> bool {
    if !follow.answered {
        return true;
    }
    let matched = |item: &Value| item.get("id") == Some(&follow.id) && item.get("result").is_some();
    match value {
        Value::Array(items) => items.iter().any(matched),
        item => matched(item),
    }
}

enum Step {
    None,
    Reply(Value),
    Follow(FollowReply),
}

struct FollowReply {
    id: Value,
    after: u64,
    reply: Option<Value>,
}

fn body_of(batch: bool, mut replies: Vec<Value>) -> Body {
    if replies.is_empty() {
        Body::Silent
    } else if batch {
        Body::Value(Value::Array(replies))
    } else {
        match replies.pop() {
            Some(value) => Body::Value(value),
            None => Body::Silent,
        }
    }
}

async fn perform(context: &Context, action: Action) -> Step {
    match action {
        Action::Reply(value) => Step::Reply(value),
        Action::Silent => Step::None,
        Action::Discover(frame) => discover(context, &frame),
        Action::Call(call) => perform_call(context, call).await,
        Action::Subscribe(sub) => {
            let after = match sub.after {
                Some(after) => after,
                None => head_seq(&context.directory).await,
            };
            let reply = if sub.notify {
                None
            } else {
                Some(wcp::subscribed(&sub.id, after))
            };
            Step::Follow(FollowReply {
                id: sub.id,
                after,
                reply,
            })
        }
    }
}

fn discover(context: &Context, frame: &Value) -> Step {
    let bytes = super::answer(frame, context.semantic_blocking);
    if bytes.is_empty() {
        return Step::None;
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => Step::Reply(value),
        Err(_) => Step::Reply(wcp::invalid_request()),
    }
}

async fn perform_call(context: &Context, call: Call) -> Step {
    let Call {
        id,
        request_id,
        command,
        shape,
        door,
        notify,
    } = call;
    let response = ask(context, request_id, *command).await;
    if notify {
        return Step::None;
    }
    Step::Reply(render(&id, &shape, &door, &response))
}

async fn ask(context: &Context, request_id: String, mut command: Command) -> Response {
    let id = request_id.clone();
    if let Some(message) = connection::owner_grant_refusal(&context.directory, &id, &command) {
        crate::text::log_line::log_json(
            &json!({"level":"warn","event":"owner_grant_refused","request_id":id}),
        );
        return unix::error(id, 0, ErrorCode::OwnerGrantOff, message);
    }
    let status = matches!(command, Command::Status | Command::StatusRecords { .. });
    crate::text::redact::redact_command(&mut command);
    let request = Request::new(id.clone(), command);
    let (tx, rx) = oneshot::channel();
    let queued_at = Instant::now();
    match context.sender.try_send(Job::new(request, tx)) {
        Ok(()) => {
            let wait = Duration::from_millis(context.config.request_timeout_ms);
            match timeout(wait, rx).await {
                Ok(Ok(reply)) => reply,
                outcome => {
                    let event = if outcome.is_err() {
                        "owner_reply_late"
                    } else {
                        "owner_reply_dropped"
                    };
                    crate::text::log_line::log_json(&json!({
                        "level": "warn",
                        "event": event,
                        "request_id": id,
                        "queue_age_ms": u64::try_from(queued_at.elapsed().as_millis()).unwrap_or(u64::MAX),
                    }));
                    unix::error(
                        id,
                        0,
                        ErrorCode::CoordinationUnavailable,
                        if status {
                            "the state owner did not answer the status request before its deadline"
                        } else {
                            "request outcome is unknown; retry the identical request ID"
                        },
                    )
                }
            }
        }
        Err(_) => unix::error(
            id,
            0,
            ErrorCode::CoordinationUnavailable,
            "state owner request queue unavailable; retry the identical request ID",
        ),
    }
}

fn render(id: &Value, shape: &Shape, door: &str, response: &Response) -> Value {
    let now_ms = unix::now_ms();
    match &response.outcome {
        Outcome::Error { code, message } => mapped_error(id, shape, door, response, code, message),
        Outcome::Conflict {
            holders,
            semantic_status,
        } => conflict_error(id, response, holders, semantic_status.as_ref()),
        Outcome::SemanticConflict {
            holder_session_id,
            symbol,
            edge,
            requested_scope,
            holder_scope,
            retry_after_ms,
            summary,
            semantic_status,
        } => semantic_error(
            id,
            response,
            holder_session_id,
            symbol,
            edge,
            requested_scope,
            holder_scope,
            *retry_after_ms,
            summary,
            semantic_status.as_ref(),
        ),
        Outcome::StaleBase { .. } => {
            stale_error(id, shape, door, response, "The admission base is stale.")
        }
        Outcome::Readiness {
            ready: false,
            reason,
            check: Some(record),
        } if matches!(shape, Shape::Verify) => exact_receipt(id, door, reason, record, response),
        Outcome::Readiness {
            ready: false,
            reason,
            ..
        } => stale_error(id, shape, door, response, reason),
        other => match shaped(shape, other, door, now_ms) {
            Some(structured_summary) => wcp::success(
                id,
                structured_summary.0,
                &structured_summary.1,
                door,
                response,
            ),
            None => wcp::failure(
                id,
                -32603,
                "INTERNAL_ERROR",
                "The coordinator returned an unexpected outcome.",
                "two-way",
                json!({}),
                Some(response),
            ),
        },
    }
}

fn shaped(shape: &Shape, outcome: &Outcome, door: &str, now_ms: u64) -> Option<(Value, String)> {
    match (shape, outcome) {
        (Shape::Register, Outcome::Session { session }) => Some((
            json!({"session": session, "live_lease_count": 0}),
            "Session registered.".into(),
        )),
        (Shape::SessionEnd, Outcome::SessionEnded { session_id }) => {
            Some((json!({"session_id": session_id}), "Session ended.".into()))
        }
        (Shape::Acquire, Outcome::Admitted { lease }) => Some((
            json!({"lease": lease, "kind": "file", "mode": "exclusive"}),
            "File lease acquired.".into(),
        )),
        (Shape::Release, Outcome::Completed { lease_id }) => {
            Some((json!({"lease_id": lease_id}), "Lease released.".into()))
        }
        (Shape::HandoffCreate, Outcome::MessageSent { message, .. }) => Some((
            json!({"message": message}),
            "Handoff left for the next session.".into(),
        )),
        (Shape::SessionList, Outcome::Status { state, .. }) => Some(session_list(state, now_ms)),
        (Shape::SessionShow { session_id }, Outcome::Status { state, .. }) => {
            session_show(state, session_id, now_ms)
        }
        (Shape::LeaseList { session_id }, Outcome::Status { state, .. }) => {
            Some(lease_list(state, session_id.as_deref()))
        }
        (Shape::HandoffList { workspace_id }, Outcome::Status { state, .. }) => {
            Some(handoff_list(state, workspace_id.as_deref()))
        }
        (
            Shape::Verify,
            Outcome::Readiness {
                ready,
                reason,
                check,
            },
        ) => verify_result(door, *ready, reason, check),
        (Shape::GateStatus { tree_oid }, Outcome::Checks { checks }) => {
            Some(gate_status(door, checks, tree_oid.as_deref()))
        }
        (Shape::Snapshot, Outcome::StateSummary { summary, head_seq }) => Some((
            json!({"summary": summary, "head_seq": head_seq}),
            "State snapshot.".into(),
        )),
        (Shape::Poll { after }, Outcome::Events { events }) => Some(poll_result(*after, events)),
        _ => None,
    }
}

fn session_list(state: &State, now_ms: u64) -> (Value, String) {
    let sessions: Vec<Value> = state
        .sessions()
        .values()
        .map(|session| session_row(state, session, now_ms))
        .collect();
    (
        json!({"sessions": sessions}),
        "Sessions currently registered.".into(),
    )
}

fn session_show(state: &State, session_id: &str, now_ms: u64) -> Option<(Value, String)> {
    let session = state
        .sessions()
        .values()
        .find(|session| session.session_id == session_id)?;
    let leases: Vec<Value> = state
        .leases()
        .values()
        .filter(|lease| lease.session_id == session_id)
        .map(json_of)
        .collect();
    let intent = state
        .intents()
        .get(session_id)
        .map(json_of)
        .unwrap_or(Value::Null);
    Some((
        json!({
            "session": session_row(state, session, now_ms),
            "leases": leases,
            "intent": intent
        }),
        "Session details.".into(),
    ))
}

fn session_row(state: &State, session: &langspan_core::Session, now_ms: u64) -> Value {
    json!({
        "session_id": session.session_id,
        "workspace_id": session.workspace_id,
        "generation": session.generation,
        "headless": session.headless,
        "live_lease_count": live_count(state, &session.session_id, now_ms)
    })
}

fn live_count(state: &State, session_id: &str, now_ms: u64) -> u64 {
    u64::try_from(
        state
            .leases()
            .values()
            .filter(|lease| {
                lease.session_id == session_id
                    && lease.status == LeaseStatus::Active
                    && lease.generation == state.generation()
                    && lease.expires_at_ms > now_ms
            })
            .count(),
    )
    .unwrap_or(u64::MAX)
}

fn lease_list(state: &State, session_id: Option<&str>) -> (Value, String) {
    let leases: Vec<Value> = state
        .leases()
        .values()
        .filter(|lease| session_id.is_none_or(|id| lease.session_id == id))
        .map(json_of)
        .collect();
    (json!({"leases": leases}), "Leases currently held.".into())
}

fn handoff_list(state: &State, workspace_id: Option<&str>) -> (Value, String) {
    let mut handoffs = Vec::new();
    for (workspace, messages) in state.messages() {
        if workspace_id.is_some_and(|id| workspace != id) {
            continue;
        }
        for message in messages {
            if matches!(message.to, Recipient::NextSession { .. }) {
                handoffs.push(json_of(message));
            }
        }
    }
    (
        json!({"handoffs": handoffs}),
        "Handoffs waiting for a next session.".into(),
    )
}

fn exact_receipt(
    id: &Value,
    door: &str,
    reason: &str,
    record: &langspan_core::CheckRecord,
    response: &Response,
) -> Value {
    let verdict = match record.result {
        CheckResult::Failed { .. } => "fail",
        CheckResult::Inconclusive {} => "hold",
        CheckResult::Passed {} if door == "one-way" => "hold",
        CheckResult::Passed {} => "pass",
    };
    wcp::success(
        id,
        json!({"verdict": verdict, "ready": false, "reason": reason, "check": record}),
        reason,
        door,
        response,
    )
}

fn verify_result(
    door: &str,
    ready: bool,
    reason: &str,
    check: &Option<langspan_core::CheckRecord>,
) -> Option<(Value, String)> {
    if !ready {
        return None;
    }
    let verdict = if door == "one-way" { "hold" } else { "pass" };
    Some((
        json!({"verdict": verdict, "ready": ready, "reason": reason, "check": check}),
        reason.to_string(),
    ))
}

fn gate_status(door: &str, checks: &[CheckView], tree_oid: Option<&str>) -> (Value, String) {
    let mut saw_pass = false;
    let mut saw_fail = false;
    for view in checks {
        if tree_oid.is_some_and(|oid| view.record.tree_oid != oid) {
            continue;
        }
        if matches!(view.applicability, Applicability::Stale) {
            continue;
        }
        match view.record.result {
            CheckResult::Failed { .. } => saw_fail = true,
            CheckResult::Passed {} => saw_pass = true,
            CheckResult::Inconclusive {} => {}
        }
    }
    let verdict = if saw_fail {
        "fail"
    } else if saw_pass && door == "one-way" {
        "hold"
    } else if saw_pass {
        "pass"
    } else {
        "hold"
    };
    (
        json!({"verdict": verdict}),
        "Gate status for the requested tree.".into(),
    )
}

fn poll_result(after: u64, events: &[langspan_core::RecordedEvent]) -> (Value, String) {
    let next_seq = events.last().map(|event| event.seq).unwrap_or(after);
    (
        json!({"events": events, "next_seq": next_seq}),
        "Events after the requested cursor.".into(),
    )
}

fn mapped_error(
    id: &Value,
    shape: &Shape,
    door: &str,
    response: &Response,
    code: &str,
    message: &str,
) -> Value {
    let (rpc, name, mapped_door) = map_code(code, message);
    let used_door = if rpc == -32003 && matches!(shape, Shape::Verify) {
        door
    } else {
        mapped_door
    };
    wcp::failure(
        id,
        rpc,
        name,
        message,
        used_door,
        json!({"code": code}),
        Some(response),
    )
}

fn map_code(code: &str, message: &str) -> (i32, &'static str, &'static str) {
    if code == "unsupported_version" {
        return (-32004, "UNSUPPORTED_VERSION", "two-way");
    }
    if code == "owner_grant_off" {
        return (-32603, "INTERNAL_ERROR", "one-way");
    }
    if code.starts_with("too_many_")
        || code == "invalid_path" && message.contains("1..64")
        || matches!(
            code,
            "remote_messages_quota"
                | "subscriptions_full"
                | "event_too_large"
                | "response_too_large"
        )
    {
        return (-32002, "BUDGET_EXCEEDED", "two-way");
    }
    if matches!(
        code,
        "stale_lease"
            | "stale_session"
            | "stale_liveness_observation"
            | "snapshot_mismatch"
            | "no_current_evidence"
    ) {
        return (-32003, "STALE_OID", "two-way");
    }
    if code.starts_with("invalid_") || code.starts_with("unknown_") {
        return (-32602, "INVALID_PARAMS", "two-way");
    }
    (-32603, "INTERNAL_ERROR", "two-way")
}

fn conflict_error(
    id: &Value,
    response: &Response,
    holders: &[langspan_core::Conflict],
    semantic_status: Option<&langspan_core::SemanticStatus>,
) -> Value {
    let mut structured = serde_json::Map::new();
    structured.insert("holders".into(), json_of(holders));
    structured.insert("retry_after_ms".into(), json!(DEFAULT_WAIT_MS));
    if let Some(status) = semantic_status {
        structured.insert("semantic_status".into(), json_of(status));
    }
    wcp::failure(
        id,
        -32001,
        "LEASE_CONFLICT",
        "Another session holds an overlapping path.",
        "two-way",
        Value::Object(structured),
        Some(response),
    )
}

#[allow(clippy::too_many_arguments)]
fn semantic_error(
    id: &Value,
    response: &Response,
    holder_session_id: &str,
    symbol: &str,
    edge: &langspan_core::SemanticEdge,
    requested_scope: &str,
    holder_scope: &str,
    retry_after_ms: u64,
    summary: &str,
    semantic_status: Option<&langspan_core::SemanticStatus>,
) -> Value {
    let mut structured = serde_json::Map::new();
    structured.insert(
        "holder_session_id".into(),
        Value::String(holder_session_id.to_string()),
    );
    structured.insert("symbol".into(), Value::String(symbol.to_string()));
    structured.insert("edge".into(), json_of(edge));
    structured.insert(
        "requestedScope".into(),
        Value::String(requested_scope.to_string()),
    );
    structured.insert(
        "holderScope".into(),
        Value::String(holder_scope.to_string()),
    );
    structured.insert("retry_after_ms".into(), json!(retry_after_ms));
    if let Some(status) = semantic_status {
        structured.insert("semantic_status".into(), json_of(status));
    }
    let summary = if summary.is_empty() {
        "A semantic conflict blocks this admission."
    } else {
        summary
    };
    wcp::failure(
        id,
        -32005,
        "SEMANTIC_CONFLICT",
        summary,
        "two-way",
        Value::Object(structured),
        Some(response),
    )
}

fn stale_error(id: &Value, shape: &Shape, door: &str, response: &Response, summary: &str) -> Value {
    let used = if matches!(shape, Shape::Verify) {
        door
    } else {
        "two-way"
    };
    wcp::failure(
        id,
        -32003,
        "STALE_OID",
        summary,
        used,
        json!({}),
        Some(response),
    )
}

fn json_of(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

async fn head_seq(directory: &std::path::Path) -> u64 {
    let path = directory.join("state.sqlite3");
    let read = tokio::task::spawn_blocking(move || {
        crate::store::EventReader::open(&path)
            .ok()
            .and_then(|reader| reader.kept().ok())
            .map(|kept| kept.1)
    });
    match read.await {
        Ok(Some(head)) => head,
        _ => 0,
    }
}
