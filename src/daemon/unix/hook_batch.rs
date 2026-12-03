//! One hook's commands, staged until the hook says it is finished.
//!
//! The owner answers other connections only between hooks. A hook that
//! drops the connection, or stays quiet past the idle limit, loses the
//! staged commands. Nothing from the hook is durable until finish.

use super::super::report_worker::ReportJob;
use super::super::subscriptions::relay::Relay;
use super::*;
use std::collections::VecDeque;
use std::time::Duration;

/// How long the owner keeps a quiet hook's staged commands. Each call
/// moves the limit. The connection's own I/O timeout is the usual way a
/// dropped hook is noticed; this covers an abort that never arrives.
const HOLD_LIMIT: Duration = Duration::from_secs(5);

pub(super) enum PollWait {
    Idle,
    Stop,
}

/// The owner-loop state a request still needs once the batch step is known.
pub(super) struct Parts<'a> {
    pub(super) graph_reader: &'a mut Option<crate::graph::Index>,
    pub(super) graph_path: &'a Path,
    pub(super) transfer_sender: &'a mpsc::SyncSender<Transfer>,
    pub(super) report_sender: &'a mpsc::SyncSender<ReportJob>,
    pub(super) owner_directory: &'a Path,
    pub(super) refusals: &'a mut langspan_core::Refusals,
    pub(super) check_sender: &'a mpsc::SyncSender<auto_check::Message>,
    pub(super) urgent: &'a mut VecDeque<String>,
    pub(super) relay: &'a Relay,
}

pub(in crate::daemon) fn job(
    request: Request,
    reply: oneshot::Sender<Response>,
    step: BatchStep,
) -> Job {
    Job {
        request,
        reply,
        of: None,
        batch: Some(step),
    }
}

pub(super) fn poll(
    parked: &mut VecDeque<Job>,
    receiver: &mpsc::Receiver<Job>,
    store: &Store,
) -> Result<Job, PollWait> {
    loop {
        if !store.deferring()
            && let Some(job) = parked.pop_front()
        {
            return Ok(job);
        }
        let wait = if store.deferring() {
            Duration::from_millis(50)
        } else {
            store.maintenance_wait(Duration::from_millis(100))
        };
        match receiver.recv_timeout(wait) {
            Ok(job) if store.deferring() && job.batch.is_none() => parked.push_back(job),
            Ok(job) => return Ok(job),
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(PollWait::Idle),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(PollWait::Stop),
        }
    }
}

pub(super) fn dispatch(store: &mut Store, job: Job, parts: &mut Parts<'_>) {
    match job.batch {
        Some(BatchStep::Abort) => {
            store.abort_hold();
            let _ = job.reply.send(boundary(store, store.deferring()));
        }
        Some(BatchStep::Finish) => {
            let reply = match store.finish_hold() {
                Ok(committed) => boundary(store, committed),
                Err(message) => error(
                    String::new(),
                    store.state().generation(),
                    ErrorCode::StorageError,
                    message.to_string(),
                ),
            };
            let _ = job.reply.send(reply);
        }
        Some(BatchStep::Call) => {
            store.begin_hold(std::time::Instant::now() + HOLD_LIMIT);
            act(store, job, parts);
        }
        None => act(store, job, parts),
    }
}

fn boundary(store: &Store, replayed: bool) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id: String::new(),
        replayed,
        generation: store.state().generation(),
        lease_valid: None,
        outcome: Outcome::ToldForgotten {
            session_id: String::new(),
            forgotten: 0,
        },
    }
}

fn act(store: &mut Store, job: Job, parts: &mut Parts<'_>) {
    panic_for_test(&job.request.request_id);
    if parts.graph_reader.is_none() {
        (*parts.graph_reader) = crate::graph::Index::open_reader(parts.graph_path).ok();
    }
    if let Some(refused) = stale_report(store.state(), &job) {
        let _ = job.reply.send(refused);
    } else if is_transfer(&job.request.command) {
        forward_transfer(store.state(), parts.transfer_sender, job);
    } else if is_report(&job.request.command) {
        forward_report(store, parts.report_sender, job);
    } else {
        let touched = touched_workspace(store.state(), &job.request.command);
        let check_before = auto_check_of(store.state(), &job.request.command);
        let boundary = boundary_session(&job.request.command);
        let registration = super::super::refusals::registration(&job.request.command);
        let mut response = handle(
            store,
            parts.graph_reader.as_ref(),
            parts.owner_directory,
            job.request,
        );
        super::super::refusals::note(
            parts.refusals,
            registration,
            store.state(),
            &mut response,
            now_ms(),
        );
        let messages = [
            auto_check_message(
                store.state(),
                parts.graph_reader.as_ref(),
                check_before,
                boundary,
                &response,
            ),
            interface_message(store.state(), parts.graph_reader.as_ref(), &response),
        ];
        for message in messages.into_iter().flatten() {
            // Never waits: a full queue loses this one
            // trigger, and the session's next one counts.
            if let Err(error) = parts.check_sender.try_send(message) {
                eprintln!(
                    "{}",
                    serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":error.to_string()})
                );
            }
        }
        // A workspace where a session just acted is scanned ahead of the rest.
        if let Some(id) = touched
            && !parts.urgent.contains(&id)
            && parts.urgent.len() < 64
        {
            parts.urgent.push_back(id);
        }
        parts.relay.answer(store.state(), response, job.reply); // Retry recovers a committed but dropped reply.
    }
}
