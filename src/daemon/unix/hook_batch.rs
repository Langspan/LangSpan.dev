//! One connection's commands, staged until that connection says it is finished.
//!
//! Another connection's batch waits, except while this one has paused so a
//! holder can release a lease. A hook that drops the connection, or stays
//! quiet past the idle limit, loses only its own staged commands. Nothing
//! from the hook is durable until its finish, and that finish succeeds only
//! when this connection's commit returns. Checks, scans, pushes and refusal
//! notes wait for that commit.

use super::super::connection::owner_grant_refusal;
use super::super::report_worker::ReportJob;
use super::super::subscriptions::relay::Relay;
use super::*;
use crate::store::{HeldEnd, HoldStart};
use std::collections::VecDeque;
use std::time::Duration;

/// How long the owner keeps a quiet hook's staged commands. Each call
/// moves the limit. The connection's own I/O timeout is the usual way a
/// dropped hook is noticed; this covers an abort that never arrives.
/// Tests set `LANGSPAN_BATCH_HOLD_MS` shorter, from 50 ms to this limit.
fn hold_limit() -> Duration {
    let ms = std::env::var("LANGSPAN_BATCH_HOLD_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map_or(5_000, |ms| ms.clamp(50, 5_000));
    Duration::from_millis(ms)
}

pub(super) enum PollWait {
    Idle,
    Stop,
}

/// Effects of staged commands. They run after this connection's commit
/// returns, and they are dropped if the batch ends another way. `parked`
/// belongs to a connection that paused, and stays there while other
/// clients commit.
#[derive(Default)]
pub(super) struct Effects {
    checks: Vec<auto_check::Message>,
    urgent: Vec<String>,
    pushes: Vec<Response>,
    conflicts: Vec<(String, String)>,
    parked: Vec<(u64, Parked)>,
}

#[derive(Default)]
struct Parked {
    checks: Vec<auto_check::Message>,
    urgent: Vec<String>,
    pushes: Vec<Response>,
    conflicts: Vec<(String, String)>,
}

impl Effects {
    fn clear_live(&mut self) {
        self.checks.clear();
        self.urgent.clear();
        self.pushes.clear();
        self.conflicts.clear();
    }

    fn park(&mut self, owner: u64) {
        self.parked.push((
            owner,
            Parked {
                checks: std::mem::take(&mut self.checks),
                urgent: std::mem::take(&mut self.urgent),
                pushes: std::mem::take(&mut self.pushes),
                conflicts: std::mem::take(&mut self.conflicts),
            },
        ));
    }

    fn restore(&mut self, owner: u64) {
        let Some(at) = self.parked.iter().position(|(id, _)| *id == owner) else {
            return;
        };
        let (_, parked) = self.parked.remove(at);
        self.checks = parked.checks;
        self.urgent = parked.urgent;
        self.pushes = parked.pushes;
        self.conflicts = parked.conflicts;
    }

    fn drop_owner(&mut self, owner: u64) {
        self.parked.retain(|(id, _)| *id != owner);
    }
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
    pub(super) effects: &'a mut Effects,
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

fn step_owner(job: &Job) -> Option<u64> {
    match job.batch {
        Some(
            BatchStep::Call(owner)
            | BatchStep::Finish(owner)
            | BatchStep::Abort(owner)
            | BatchStep::Pause(owner),
        ) => Some(owner),
        None => None,
    }
}

fn owns_hold(store: &Store, job: &Job) -> bool {
    step_owner(job).is_some_and(|owner| store.holds(owner))
}

pub(super) fn poll(
    parked: &mut VecDeque<Job>,
    receiver: &mpsc::Receiver<Job>,
    store: &mut Store,
    effects: &mut Effects,
) -> Result<Job, PollWait> {
    loop {
        if store.deferring() {
            if let Some(at) = parked.iter().position(|job| owns_hold(store, job))
                && let Some(job) = parked.remove(at)
            {
                return Ok(job);
            }
        } else if let Some(job) = parked.pop_front() {
            return Ok(job);
        }
        let wait = if store.deferring() {
            Duration::from_millis(50)
        } else {
            store.maintenance_wait(Duration::from_millis(100))
        };
        match receiver.recv_timeout(wait) {
            Ok(job) if store.deferring() && !owns_hold(store, &job) => parked.push_back(job),
            Ok(job) => return Ok(job),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if store.expire_hold() {
                    effects.clear_live();
                }
                for owner in store.expire_shelved() {
                    effects.drop_owner(owner);
                }
                return Err(PollWait::Idle);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(PollWait::Stop),
        }
    }
}

pub(super) fn dispatch(store: &mut Store, job: Job, parts: &mut Parts<'_>) {
    match job.batch {
        Some(BatchStep::Abort(owner)) => {
            let open = store.holds(owner);
            let paused = store.yielded(owner);
            if store.abort_hold(owner) {
                if open {
                    parts.effects.clear_live();
                }
                if paused {
                    parts.effects.drop_owner(owner);
                }
            } else if !store.deferring() {
                parts.effects.clear_live();
            }
            let _ = job.reply.send(boundary(store, false));
        }
        Some(BatchStep::Pause(owner)) => pause(store, owner, job, parts),
        Some(BatchStep::Finish(owner)) => finish(store, owner, job, parts),
        Some(BatchStep::Call(owner)) => call(store, owner, job, parts),
        None => act(store, job, parts),
    }
}

fn call(store: &mut Store, owner: u64, job: Job, parts: &mut Parts<'_>) {
    if store.yielded(owner) && matches!(job.request.command.route(), langspan_core::Route::Read) {
        if let Some(message) = owner_grant_refusal(parts.owner_directory, &job.request.command) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"owner_grant_refused","request_id":job.request.request_id})
            );
            refuse(job, store, ErrorCode::OwnerGrantOff, message);
            return;
        }
        yielded_read(store, owner, job, parts);
        return;
    }
    if let Err(error) = resume_for(store, owner, parts) {
        refuse(job, store, ErrorCode::StorageError, error.to_string());
        return;
    }
    match store.begin_hold(owner, std::time::Instant::now() + hold_limit()) {
        HoldStart::Open => {}
        HoldStart::Ended => {
            refuse(
                job,
                store,
                ErrorCode::CoordinationUnavailable,
                "this connection's hook batch has ended; retry its request ids",
            );
            return;
        }
        HoldStart::Busy => {
            refuse(
                job,
                store,
                ErrorCode::CoordinationUnavailable,
                "another hook is committing; retry the request",
            );
            return;
        }
    }
    if let Some(message) = owner_grant_refusal(parts.owner_directory, &job.request.command) {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warn","event":"owner_grant_refused","request_id":job.request.request_id})
        );
        refuse(job, store, ErrorCode::OwnerGrantOff, message);
        return;
    }
    act(store, job, parts);
}

fn pause(store: &mut Store, owner: u64, job: Job, parts: &mut Parts<'_>) {
    if store.yield_hold(owner) {
        parts.effects.park(owner);
        let _ = job.reply.send(boundary(store, false));
        return;
    }
    let _ = job.reply.send(missing(store));
}

fn resume_for(
    store: &mut Store,
    owner: u64,
    parts: &mut Parts<'_>,
) -> crate::store::StoreResult<()> {
    match store.resume_hold(owner) {
        Ok(true) => {
            parts.effects.restore(owner);
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(error) => {
            parts.effects.drop_owner(owner);
            Err(error)
        }
    }
}

/// A read while this connection is paused. Other clients keep the actor.
fn yielded_read(store: &mut Store, owner: u64, job: Job, parts: &mut Parts<'_>) {
    let until = std::time::Instant::now() + hold_limit();
    if let Err(message) = store.project_shelved(owner) {
        refuse(job, store, ErrorCode::StorageError, message.to_string());
        return;
    }
    act(store, job, parts);
    store.restore_shelved(owner, until);
}

fn finish(store: &mut Store, owner: u64, job: Job, parts: &mut Parts<'_>) {
    if let Err(err) = resume_for(store, owner, parts) {
        let _ = job.reply.send(error(
            String::new(),
            store.state().generation(),
            ErrorCode::CoordinationUnavailable,
            err.to_string(),
        ));
        return;
    }
    let reply = match store.finish_hold(owner) {
        Ok(HeldEnd::Committed) => {
            flush(store, parts);
            boundary(store, true)
        }
        Ok(HeldEnd::Clean) => {
            parts.effects.clear_live();
            boundary(store, false)
        }
        Ok(HeldEnd::Missing) => {
            if !store.deferring() {
                parts.effects.clear_live();
            }
            missing(store)
        }
        Err(err) => {
            parts.effects.clear_live();
            error(
                String::new(),
                store.state().generation(),
                ErrorCode::StorageError,
                store_failed(parts.owner_directory, err),
            )
        }
    };
    let _ = job.reply.send(reply);
}

fn refuse(job: Job, store: &Store, code: impl Into<String>, message: impl Into<String>) {
    let id = job.request.request_id;
    let _ = job
        .reply
        .send(error(id, store.state().generation(), code, message));
}

fn missing(store: &Store) -> Response {
    error(
        String::new(),
        store.state().generation(),
        ErrorCode::CoordinationUnavailable,
        "this connection has no hook batch to commit; retry its request ids",
    )
}

/// `committed` is carried in `replayed` so the connection can tell a
/// returned commit from a transaction that wrote nothing. This reply is
/// not a stored receipt.
fn boundary(store: &Store, committed: bool) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id: String::new(),
        replayed: committed,
        generation: store.state().generation(),
        lease_valid: None,
        outcome: Outcome::ToldForgotten {
            session_id: String::new(),
            forgotten: 0,
        },
    }
}

fn flush(store: &Store, parts: &mut Parts<'_>) {
    let effects = Parked {
        checks: std::mem::take(&mut parts.effects.checks),
        urgent: std::mem::take(&mut parts.effects.urgent),
        pushes: std::mem::take(&mut parts.effects.pushes),
        conflicts: std::mem::take(&mut parts.effects.conflicts),
    };
    for message in effects.checks {
        // Never waits: a full queue loses this one trigger.
        if let Err(send_error) = parts.check_sender.try_send(message) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":send_error.to_string()})
            );
        }
    }
    for id in effects.urgent {
        if !parts.urgent.contains(&id) && parts.urgent.len() < 64 {
            parts.urgent.push_back(id);
        }
    }
    for response in effects.pushes {
        parts.relay.publish(store.state(), response);
    }
    let now = now_ms();
    for (workspace_id, root) in effects.conflicts {
        parts.refusals.record(workspace_id, root, now);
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
        if store.deferring() {
            let id = job.request.request_id.clone();
            let _ = job.reply.send(error(
                id,
                store.state().generation(),
                ErrorCode::InvalidRequest,
                "send an export or import on its own connection; a hook batch does not write that file",
            ));
        } else {
            forward_transfer(store.state(), parts.transfer_sender, job);
        }
    } else if is_report(&job.request.command) {
        forward_report(store, parts.report_sender, job);
    } else {
        decide(store, job, parts);
    }
}

fn decide(store: &mut Store, job: Job, parts: &mut Parts<'_>) {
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
    let deferring = store.deferring();
    if deferring {
        hold_effects(
            parts,
            store,
            registration,
            &mut response,
            check_before,
            boundary,
        );
    } else {
        super::super::refusals::note(
            parts.refusals,
            registration,
            store.state(),
            &mut response,
            now_ms(),
        );
        send_checks(parts, store, check_before, boundary, &response);
    }
    if let Some(id) = touched
        && !parts.urgent.contains(&id)
        && parts.urgent.len() < 64
    {
        if deferring {
            parts.effects.urgent.push(id);
        } else {
            parts.urgent.push_back(id);
        }
    }
    if deferring {
        if Relay::wants_push(&response) {
            parts.effects.pushes.push(response.clone());
        }
        let _ = job.reply.send(response);
    } else {
        parts.relay.answer(store.state(), response, job.reply);
    }
}

fn hold_effects(
    parts: &mut Parts<'_>,
    store: &Store,
    registration: Option<(String, String)>,
    response: &mut Response,
    check_before: Option<CheckBefore>,
    boundary: Option<String>,
) {
    if let Outcome::Error { code, .. } = &response.outcome
        && code == ErrorCode::WorkspaceConflict.as_str()
        && let Some(conflict) = registration
    {
        parts.effects.conflicts.push(conflict);
    }
    if let Outcome::Dashboard { dashboard } = &mut response.outcome {
        dashboard.refused_roots = parts.refusals.rows(store.state(), now_ms());
    }
    queue_checks(parts, store, check_before, boundary, response);
}

fn send_checks(
    parts: &mut Parts<'_>,
    store: &Store,
    check_before: Option<CheckBefore>,
    boundary: Option<String>,
    response: &Response,
) {
    let messages = check_messages(parts, store, check_before, boundary, response);
    for message in messages {
        if let Err(send_error) = parts.check_sender.try_send(message) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":send_error.to_string()})
            );
        }
    }
}

fn queue_checks(
    parts: &mut Parts<'_>,
    store: &Store,
    check_before: Option<CheckBefore>,
    boundary: Option<String>,
    response: &Response,
) {
    parts.effects.checks.extend(check_messages(
        parts,
        store,
        check_before,
        boundary,
        response,
    ));
}

fn check_messages(
    parts: &Parts<'_>,
    store: &Store,
    check_before: Option<CheckBefore>,
    boundary: Option<String>,
    response: &Response,
) -> Vec<auto_check::Message> {
    [
        auto_check_message(
            store.state(),
            parts.graph_reader.as_ref(),
            check_before,
            boundary,
            response,
        ),
        interface_message(store.state(), parts.graph_reader.as_ref(), response),
    ]
    .into_iter()
    .flatten()
    .collect()
}
