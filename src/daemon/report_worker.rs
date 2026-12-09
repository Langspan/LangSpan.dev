//! Reports read off the state owner on a dedicated connection (issue #581).

use super::unix::{Job, error, store_failed, unsupported_version};
use crate::protocol::{self, PROTOCOL_VERSION, Response};
use crate::store::{ReportReader, Store, wall_now_ms};
use langspan_core::{Command, ErrorCode, Outcome, validate_request_id};
use std::{path::Path, sync::mpsc};
use tokio::sync::oneshot;

pub(super) struct ReportJob {
    request_id: String,
    generation: u64,
    workspace_id: String,
    from_ms: u64,
    wall_ms: u64,
    reply: oneshot::Sender<Response>,
}

const REPORT_QUEUE: usize = 4;

pub(super) fn is_report(command: &Command) -> bool {
    matches!(command, Command::Report { .. })
}

fn answer(request_id: String, generation: u64, outcome: Outcome) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id,
        replayed: false,
        generation,
        lease_valid: None,
        outcome,
    }
}

/// Validates a report request on the owner and queues it for the reader thread.
pub(super) fn forward_report(store: &Store, reports: &mpsc::SyncSender<ReportJob>, job: Job) {
    let generation = store.state().generation();
    let request_id = job.request.request_id;
    let Command::Report {
        workspace_id,
        from_ms,
    } = job.request.command
    else {
        return;
    };
    let refuse =
        |code: ErrorCode, message: String| error(request_id.clone(), generation, code, message);
    let wall_ms = wall_now_ms();
    let refused = if !protocol::answers(job.request.version) {
        Some(refuse(ErrorCode::UnsupportedVersion, unsupported_version()))
    } else if let Err(e) = validate_request_id(&request_id) {
        Some(refuse(ErrorCode::InvalidRequestId, e.message))
    } else {
        store
            .report_refused(&workspace_id, from_ms, wall_ms)
            .map(|outcome| answer(request_id.clone(), generation, outcome))
    };
    if let Some(refused) = refused {
        let _ = job.reply.send(refused);
        return;
    }
    let report = ReportJob {
        request_id: request_id.clone(),
        generation,
        workspace_id,
        from_ms,
        wall_ms,
        reply: job.reply,
    };
    if let Err(err) = reports.try_send(report) {
        let (code, message, report) = match err {
            mpsc::TrySendError::Full(r) => (
                ErrorCode::ReportBusy,
                "other reports are being read; ask again when they finish",
                r,
            ),
            mpsc::TrySendError::Disconnected(r) => (
                ErrorCode::ReportUnavailable,
                "the report reader has stopped; restart the coordinator with `langspan daemon`",
                r,
            ),
        };
        let _ = report.reply.send(refuse(code, message.into()));
    }
}

/// Opens the report reader on `state_dir` and spawns its worker thread.
pub(super) fn start_report_reader(
    state_dir: &Path,
    _store: &Store,
) -> Result<mpsc::SyncSender<ReportJob>, crate::Error> {
    let mut reader = ReportReader::open(&state_dir.join("state.sqlite3"))
        .map_err(|e| format!("open the report reader on the coordination store: {e}"))?;
    let (sender, jobs) = mpsc::sync_channel::<ReportJob>(REPORT_QUEUE);
    let state_dir = state_dir.to_path_buf();
    std::thread::Builder::new()
        .name("langspan-reports".into())
        .spawn(move || {
            while let Ok(job) = jobs.recv() {
                let outcome = reader
                    .report(&job.workspace_id, job.from_ms, job.wall_ms)
                    .unwrap_or_else(|e| Outcome::Error {
                        code: "storage_error".into(),
                        message: store_failed(&state_dir, e),
                    });
                let _ = job
                    .reply
                    .send(answer(job.request_id, job.generation, outcome));
            }
        })?;
    Ok(sender)
}
