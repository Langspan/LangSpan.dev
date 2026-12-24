//! The store's slow upkeep, done beside the state owner so that no request
//! waits for it: counting the receipts this build cannot read, and working out
//! a compaction, which the owner then applies in slices.

use super::unix::Job;
use crate::protocol::{PROTOCOL_VERSION, Response};
use crate::store::{
    Store, StoreResult,
    retention::{self, Plan},
};
use crate::text::log_line::log_json;
use langspan_core::{Command, ErrorCode, Outcome, validate_request_id};
use std::{
    collections::VecDeque,
    io,
    path::{Path, PathBuf},
    thread::JoinHandle,
};

/// Count, once, the receipts this build cannot read, and warn when there are
/// any. They stop nothing: a retry of one is settled when it comes.
pub(super) fn count_unreadable_receipts(database: PathBuf) -> io::Result<()> {
    std::thread::Builder::new()
        .name("langspan-receipts".into())
        .spawn(move || match retention::unreadable_receipts(&database) {
            Ok(0) => {}
            Ok(count) => log_json(&serde_json::json!({
                "level": "warn",
                "event": "receipts_unreadable",
                "count": count,
                "detail": "receipts this build cannot read were skipped; a retry of one of their requests is answered from the event log when it can be worked out again, and otherwise refused without running the request again",
            })),
            Err(error) => log_json(&serde_json::json!({
                "level": "warn",
                "event": "receipts_not_counted",
                "detail": error.to_string(),
            })),
        })?;
    Ok(())
}

/// A plan, or why it is refused, or why it could not be worked out.
type WorkedOut = Result<Result<Plan, Outcome>, String>;

/// The compaction of the event log, daily or asked for. All of it runs beside
/// the state owner or in small steps between requests. A failure is a log line, tried again the next day.
#[derive(Default)]
pub(super) struct Compaction {
    work: Work,
    /// Compactions people asked for, not started yet.
    asked: VecDeque<Box<Job>>,
}

#[derive(Default)]
enum Work {
    #[default]
    Idle,
    /// Worked out for the day, or for the person who asked.
    Planning(JoinHandle<WorkedOut>, Option<Box<Job>>),
}

impl Compaction {
    /// Take `job` over if it is a compaction the store would work out.
    pub(super) fn takes(&mut self, store: &mut Store, job: Job, now_ms: u64) -> Option<Job> {
        let Command::Compact { keep_days, .. } = job.request.command else {
            return Some(job);
        };
        let id = &job.request.request_id;
        if job.request.version != PROTOCOL_VERSION
            || validate_request_id(id).is_err()
            || !retention::can_keep(keep_days)
            || !matches!(store.replay(id, &job.request.command, now_ms), Ok(None))
        {
            return Some(job);
        }
        self.asked.push_back(Box::new(job));
        None
    }

    pub(super) fn is_busy(&self) -> bool {
        !matches!(self.work, Work::Idle) || !self.asked.is_empty()
    }

    pub(super) fn start(&mut self, store: &Store, database: &Path, keep_days: u32) {
        if matches!(self.work, Work::Idle) {
            self.plan(store, database, keep_days, None);
        }
    }

    fn plan(&mut self, store: &Store, database: &Path, keep_days: u32, asked: Option<Box<Job>>) {
        match worked_out(store, database, keep_days) {
            Ok(worker) => self.work = Work::Planning(worker, asked),
            Err(error) => answer(store, asked, storage_error(&error)),
        }
    }

    /// Do the next small step.
    pub(super) fn step(&mut self, store: &mut Store, database: &Path) {
        match store.compaction_step() {
            Ok(None) => {}
            Ok(Some(report)) => {
                log_json(&serde_json::json!({"level":"info","event":"compacted","report":report}));
            }
            Err(error) => failed(&error.to_string()),
        }
        self.serve_asked(store, database);
        self.work = match std::mem::take(&mut self.work) {
            Work::Planning(worker, asked) if worker.is_finished() => {
                planned(store, worker, asked);
                Work::Idle
            }
            work => work,
        };
    }

    /// Start the next compaction asked for, once nothing else runs. One that
    /// asks for what is being deleted already is answered at once.
    fn serve_asked(&mut self, store: &Store, database: &Path) {
        self.asked.retain(|job| !job.reply.is_closed());
        if !matches!(self.work, Work::Idle) || store.chain_pending() {
            return;
        }
        let Some(job) = self.asked.pop_front() else {
            return;
        };
        let Command::Compact { keep_days, apply } = job.request.command else {
            return;
        };
        match store.compacting().filter(|_| apply) {
            None => self.plan(store, database, keep_days, Some(job)),
            Some(report) if report.keep_days == keep_days => {
                let report = report.clone();
                answer(store, Some(job), Outcome::Compaction { report });
            }
            Some(_) => self.asked.push_front(job),
        }
    }
}

/// Begin the compaction worked out, unless a person asked only what it would
/// delete, and tell who asked.
fn planned(store: &mut Store, worker: JoinHandle<WorkedOut>, asked: Option<Box<Job>>) {
    let apply = asked
        .as_ref()
        .is_none_or(|job| matches!(job.request.command, Command::Compact { apply, .. } if apply));
    let outcome = match worker.join() {
        Ok(Ok(Ok(plan))) => {
            let report = plan.report(apply);
            match (apply && !plan.is_empty()).then(|| store.begin_compaction(plan)) {
                Some(Err(error)) => storage_error(&error),
                Some(Ok(())) | None => Outcome::Compaction { report },
            }
        }
        Ok(Ok(Err(refused))) => refused,
        Ok(Err(detail)) => storage_error(detail),
        Err(_) => storage_error("the thread working it out panicked"),
    };
    answer(store, asked, outcome);
}

fn worked_out(
    store: &Store,
    database: &Path,
    keep_days: u32,
) -> StoreResult<JoinHandle<WorkedOut>> {
    let basis = store.compaction_basis(keep_days)?;
    let database = database.to_owned();
    Ok(std::thread::Builder::new()
        .name("langspan-compaction".into())
        .spawn(move || {
            basis
                .plan_beside(&database)
                .map_err(|error| error.to_string())
        })?)
}

/// Tell who asked, or log what went wrong with the day's own.
fn answer(store: &Store, asked: Option<Box<Job>>, outcome: Outcome) {
    match (asked, outcome) {
        (Some(job), outcome) => {
            let _ = job.reply.send(Response {
                version: PROTOCOL_VERSION,
                request_id: job.request.request_id,
                replayed: false,
                generation: store.state().generation(),
                lease_valid: None,
                outcome,
            });
        }
        (None, Outcome::Error { code, message }) => failed(&format!("{code}: {message}")),
        (None, _) => {}
    }
}

fn storage_error(error: impl std::fmt::Display) -> Outcome {
    Outcome::Error {
        code: ErrorCode::StorageError.into(),
        message: format!("the compaction did not run: {error}"),
    }
}

fn failed(detail: &str) {
    log_json(&serde_json::json!({"level":"error","event":"compaction_failed","detail":detail}));
}
