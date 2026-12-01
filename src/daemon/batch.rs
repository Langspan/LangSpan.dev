//! Single-transaction multi-request connections on the local endpoint (issue #963).
//!
//! A client opens a batched connection by sending `{"type":"begin_batch"}\n`,
//! exchanges ordinary `Request`/`Response` lines inside one lazily opened
//! SQLite transaction, and closes cleanly with `{"type":"commit_batch"}\n`.
//! Disconnecting, timing out or sending `{"type":"abort_batch"}\n` rolls the
//! transaction back so no half-applied hook persists.

use super::connection::{
    Context, ReadFailure, encode_reply, invalid_request, owner_grant_refusal, read_line,
};
use super::endpoint::{EndpointReader, EndpointWriter};
use super::index_worker::is_transfer;
use super::unix::{Job, error};
use crate::{
    auto_check,
    protocol::{PROTOCOL_VERSION, Request, Response},
    store::Store,
};
use langspan_core::ErrorCode;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    sync::oneshot,
    time::timeout,
};

/// Maximum ordinary requests permitted in one batched connection.
pub(super) const MAX_BATCH_REQUESTS: usize = 64;

/// One control or request step sent from `serve_batch` to `langspan-owner`.
pub(super) enum BatchAction {
    Request {
        request: Box<Request>,
        reply: oneshot::Sender<Response>,
    },
    Commit {
        reply: oneshot::Sender<Result<u64, crate::Error>>,
    },
}

/// Ownership handoff for one batched connection on the single writer thread.
pub(super) struct BatchSession {
    pub(super) actions: mpsc::Receiver<BatchAction>,
    pub(super) ready: oneshot::Sender<Result<(), crate::Error>>,
    pub(super) idle_timeout: Duration,
    pub(super) deadline: Instant,
}

#[derive(Deserialize)]
struct ControlFrame {
    #[serde(rename = "type")]
    kind: String,
}

fn control_kind(bytes: &[u8]) -> Option<String> {
    serde_json::from_slice::<ControlFrame>(bytes)
        .ok()
        .map(|frame| frame.kind)
}

/// Whether `bytes` opens a batched connection.
pub(super) fn is_begin(bytes: &[u8]) -> bool {
    control_kind(bytes).as_deref() == Some("begin_batch")
}

fn is_commit(bytes: &[u8]) -> bool {
    control_kind(bytes).as_deref() == Some("commit_batch")
}

fn is_abort(bytes: &[u8]) -> bool {
    control_kind(bytes).as_deref() == Some("abort_batch")
}

fn batch_error_frame(code: ErrorCode, message: &str) -> Vec<u8> {
    let mut line = serde_json::to_vec(&serde_json::json!({
        "type": "batch_error",
        "code": code.as_str(),
        "message": message,
    }))
    .unwrap_or_default();
    line.push(b'\n');
    line
}

fn batch_committed_frame(commits: u64) -> Vec<u8> {
    let mut line = serde_json::to_vec(&serde_json::json!({
        "type": "batch_committed",
        "commits": commits,
    }))
    .unwrap_or_default();
    line.push(b'\n');
    line
}

/// Serves one batched connection until `commit_batch`, `abort_batch`, EOF,
/// error or timeout. Returning without sending `BatchAction::Commit` drops
/// the action sender so `langspan-owner` rolls the transaction back.
pub(super) async fn serve_batch(
    mut reader: BufReader<EndpointReader>,
    mut writer: EndpointWriter,
    context: &Context,
) {
    let io_timeout = Duration::from_millis(context.config.io_timeout_ms);
    let request_timeout = Duration::from_millis(context.config.request_timeout_ms);
    let deadline = Instant::now() + request_timeout;
    let (action_tx, action_rx) = mpsc::sync_channel::<BatchAction>(1);
    let (ready_tx, ready_rx) = oneshot::channel();
    let session = BatchSession {
        actions: action_rx,
        ready: ready_tx,
        idle_timeout: io_timeout,
        deadline,
    };
    if context.sender.try_send(Job::batch(session)).is_err() {
        let frame = batch_error_frame(
            ErrorCode::CoordinationUnavailable,
            "coordinator queue unavailable; retry the identical request ID",
        );
        let _ = timeout(io_timeout, writer.write_all(&frame)).await;
        return;
    }
    match timeout(request_timeout, ready_rx).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(why))) => {
            let frame = batch_error_frame(ErrorCode::StorageError, &why.to_string());
            let _ = timeout(io_timeout, writer.write_all(&frame)).await;
            return;
        }
        _ => {
            let frame = batch_error_frame(
                ErrorCode::CoordinationUnavailable,
                "coordinator did not open the batch before the deadline",
            );
            let _ = timeout(io_timeout, writer.write_all(&frame)).await;
            return;
        }
    }
    if !matches!(
        timeout(
            io_timeout,
            writer.write_all(b"{\"type\":\"batch_ready\"}\n")
        )
        .await,
        Ok(Ok(()))
    ) {
        return;
    }

    let mut count = 0usize;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let step_wait = io_timeout.min(remaining);
        let bytes = match timeout(step_wait, read_line(&mut reader)).await {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) | Ok(Err(_)) | Err(_) => return,
        };
        context.activity.touch();
        if is_commit(&bytes) {
            let (tx, rx) = oneshot::channel();
            if action_tx
                .try_send(BatchAction::Commit { reply: tx })
                .is_err()
            {
                let frame = batch_error_frame(
                    ErrorCode::CoordinationUnavailable,
                    "batch closed before commit; retry with the same request IDs",
                );
                let _ = timeout(io_timeout, writer.write_all(&frame)).await;
                return;
            }
            let frame = match timeout(request_timeout, rx).await {
                Ok(Ok(Ok(commits))) => batch_committed_frame(commits),
                Ok(Ok(Err(why))) => batch_error_frame(ErrorCode::StorageError, &why.to_string()),
                _ => batch_error_frame(
                    ErrorCode::CoordinationUnavailable,
                    "batch commit outcome is unknown; retry with the same request IDs",
                ),
            };
            let _ = timeout(io_timeout, writer.write_all(&frame)).await;
            return;
        }
        if is_abort(&bytes) {
            return;
        }
        if count >= MAX_BATCH_REQUESTS {
            let frame = batch_error_frame(
                ErrorCode::InvalidRequest,
                "batch exceeded the per-connection request limit and was rolled back",
            );
            let _ = timeout(io_timeout, writer.write_all(&frame)).await;
            return;
        }
        count += 1;
        let line = answer_step(Ok(bytes), &action_tx, context).await;
        if !matches!(
            timeout(io_timeout, writer.write_all(&line)).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
}

/// Executes one request line inside an active batch and encodes its response
/// with the same version, capability and frame bounds as a single request.
async fn answer_step(
    read: Result<Vec<u8>, ReadFailure>,
    action_tx: &mpsc::SyncSender<BatchAction>,
    context: &Context,
) -> Vec<u8> {
    let (config, directory) = (&context.config, &context.directory);
    let mut asked = PROTOCOL_VERSION;
    let mut named: Option<Vec<String>> = None;
    let reply = match read {
        Ok(bytes) => match serde_json::from_slice::<Request>(&bytes) {
            Ok(mut request) => 'reply: {
                asked = request.version;
                named.clone_from(&request.capabilities);
                crate::text::redact::redact_command(&mut request.command);
                let id = request.request_id.clone();
                if let Some(message) = owner_grant_refusal(directory, &request.command) {
                    eprintln!(
                        "{}",
                        serde_json::json!({"level":"warn","event":"owner_grant_refused","request_id":id})
                    );
                    break 'reply error(id, 0, ErrorCode::OwnerGrantOff, message);
                }
                let transfer = is_transfer(&request.command);
                let (tx, rx) = oneshot::channel();
                match action_tx.try_send(BatchAction::Request {
                    request: Box::new(request),
                    reply: tx,
                }) {
                    Ok(()) => {
                        let wait = if transfer {
                            super::index_worker::TRANSFER_WAIT
                        } else {
                            Duration::from_millis(config.request_timeout_ms)
                        };
                        match timeout(wait, rx).await {
                            Ok(Ok(reply)) => reply,
                            _ => error(
                                id,
                                0,
                                ErrorCode::CoordinationUnavailable,
                                "request outcome is unknown; retry the identical request ID",
                            ),
                        }
                    }
                    Err(_) => error(
                        id,
                        0,
                        ErrorCode::CoordinationUnavailable,
                        "coordinator batch unavailable; retry the identical request ID",
                    ),
                }
            }
            Err(_) => {
                let request = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
                let field = |key| request.as_ref().and_then(|request| request.get(key));
                if let Some(version) = field("version")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|version| u16::try_from(version).ok())
                {
                    asked = version;
                }
                named = field("capabilities")
                    .and_then(|names| serde_json::from_value(names.clone()).ok());
                error(
                    String::new(),
                    0,
                    ErrorCode::InvalidRequest,
                    invalid_request(),
                )
            }
        },
        Err(ReadFailure::Frame(e)) => {
            error(String::new(), 0, ErrorCode::InvalidFrame, e.to_string())
        }
        Err(ReadFailure::Timeout) => error(
            String::new(),
            0,
            ErrorCode::ReadTimeout,
            "JSON request was not received before the I/O deadline",
        ),
    };
    encode_reply(reply, asked, named.as_deref(), directory).await
}

/// Dispatches automatic-check triggers and urgent-scan workspace IDs after
/// their state changes have committed.
pub(super) fn publish_effects(
    check_sender: &mpsc::SyncSender<auto_check::Message>,
    urgent: &mut VecDeque<String>,
    messages: impl IntoIterator<Item = auto_check::Message>,
    touched: impl IntoIterator<Item = String>,
) {
    for message in messages {
        // Never waits: a full queue loses this one trigger, and the session's
        // next one counts.
        if let Err(error) = check_sender.try_send(message) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":error.to_string()})
            );
        }
    }
    // A workspace where a session just acted is scanned ahead of the rest.
    for id in touched {
        if !urgent.contains(&id) && urgent.len() < 64 {
            urgent.push_back(id);
        }
    }
}

/// Runs one batched connection on the single writer thread (`langspan-owner`).
/// Keeps one lazily opened SQLite transaction across every request, committing
/// once on `BatchAction::Commit` (returning the deferred effects to publish)
/// or rolling back on disconnect or timeout.
pub(super) fn run_batch(
    session: BatchSession,
    store: &mut Store,
    directory: &Path,
    mut step: impl FnMut(
        &mut Store,
        Request,
        oneshot::Sender<Response>,
        &mut (Vec<auto_check::Message>, Vec<String>),
    ),
) -> Option<(Vec<auto_check::Message>, Vec<String>)> {
    if let Err(error) = store.begin_batch() {
        let _ = session.ready.send(Err(error));
        return None;
    }
    if session.ready.send(Ok(())).is_err() {
        store.rollback_batch();
        return None;
    }
    let mut deferred = (Vec::new(), Vec::new());
    loop {
        let remaining = session.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            store.rollback_batch();
            return None;
        }
        let wait = session.idle_timeout.min(remaining);
        match session.actions.recv_timeout(wait) {
            Ok(BatchAction::Request { request, reply }) => {
                step(store, *request, reply, &mut deferred);
            }
            Ok(BatchAction::Commit { reply }) => match store.commit_batch() {
                Ok(commits) => {
                    let _ = reply.send(Ok(commits));
                    return Some(deferred);
                }
                Err(error) => {
                    let _ = reply.send(Err(super::unix::store_failed(directory, error).into()));
                    return None;
                }
            },
            Err(mpsc::RecvTimeoutError::Disconnected | mpsc::RecvTimeoutError::Timeout) => {
                store.rollback_batch();
                return None;
            }
        }
    }
}
