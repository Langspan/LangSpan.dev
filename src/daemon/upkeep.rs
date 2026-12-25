//! The store's slow upkeep, done beside the state owner so that no request
//! waits for it: unreadable receipts, compactions, and free space.

use crate::store::{
    Store, StoreResult,
    retention::{self, Plan},
};
use crate::text::log_line::log_json;
use std::{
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

type WorkedOut = Result<Plan, String>;

#[derive(Default)]
pub(super) enum Compaction {
    #[default]
    Idle,
    Planning(JoinHandle<WorkedOut>),
    GivingBack,
}

impl Compaction {
    pub(super) fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn start(&mut self, store: &Store, database: &Path, keep_days: u32) {
        if matches!(self, Self::Idle | Self::GivingBack) {
            match worked_out(store, database, keep_days) {
                Ok(worker) => *self = Self::Planning(worker),
                Err(error) => failed(&error.to_string()),
            }
        }
    }

    pub(super) fn step(&mut self, store: &mut Store, idle: bool) {
        match store.compaction_step() {
            Ok(None) => {}
            Ok(Some(report)) => {
                log_json(&serde_json::json!({"level":"info","event":"compacted","report":report}));
            }
            Err(error) => failed(&error.to_string()),
        }
        *self = match std::mem::take(self) {
            Self::Planning(worker) if worker.is_finished() => {
                planned(store, worker);
                Self::GivingBack
            }
            Self::GivingBack if idle && store.compacting().is_none() => give_back(store),
            work => work,
        };
    }
}

fn planned(store: &mut Store, worker: JoinHandle<WorkedOut>) {
    let begun = match worker.join() {
        Ok(Ok(plan)) if plan.is_empty() => return,
        Ok(Ok(plan)) => store.begin_compaction(plan).map_err(|e| e.to_string()),
        Ok(Err(detail)) => Err(detail),
        Err(_) => Err("the thread working it out panicked".into()),
    };
    if let Err(detail) = begun {
        failed(&detail);
    }
}

fn give_back(store: &Store) -> Compaction {
    match store.give_space_back() {
        Ok(true) => Compaction::GivingBack,
        Ok(false) => Compaction::Idle,
        Err(error) => {
            log_json(&serde_json::json!({
                "level": "warn", "event": "space_not_given_back", "detail": error.to_string()
            }));
            Compaction::Idle
        }
    }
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

fn failed(detail: &str) {
    log_json(&serde_json::json!({"level":"error","event":"compaction_failed","detail":detail}));
}
