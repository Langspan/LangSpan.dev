//! The store's slow upkeep, done beside the state owner so that no request
//! waits for it: counting the receipts this build cannot read, and working
//! out the daily compaction, which the owner then applies in slices.

use crate::store::{
    Store, StoreResult,
    retention::{self, Plan},
};
use crate::text::log_line::log_json;
use langspan_core::Outcome;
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

/// The daily compaction. Its outcome is a log line; a failure is tried again
/// the next day.
#[derive(Default)]
pub(super) struct Compaction(Option<JoinHandle<Result<Plan, String>>>);

impl Compaction {
    pub(super) fn start(&mut self, store: &Store, database: &Path, keep_days: u32) {
        if self.0.is_none() {
            match worked_out(store, database, keep_days) {
                Ok(worker) => self.0 = Some(worker),
                Err(error) => failed(&error.to_string()),
            }
        }
    }

    /// Take the plan once it is worked out, or delete the next slice.
    pub(super) fn step(&mut self, store: &mut Store) {
        if let Some(worker) = self.0.take_if(|worker| worker.is_finished()) {
            match worker.join() {
                Ok(Ok(plan)) if plan.is_empty() => {}
                Ok(Ok(plan)) => {
                    if let Err(error) = store.begin_compaction(plan) {
                        failed(&error.to_string());
                    }
                }
                Ok(Err(detail)) => failed(&detail),
                Err(_) => failed("the thread working it out panicked"),
            }
            return;
        }
        match store.compaction_step() {
            Ok(None) => {}
            Ok(Some(report)) => {
                log_json(&serde_json::json!({"level":"info","event":"compacted","report":report}))
            }
            Err(error) => failed(&error.to_string()),
        }
    }
}

fn worked_out(
    store: &Store,
    database: &Path,
    keep_days: u32,
) -> StoreResult<JoinHandle<Result<Plan, String>>> {
    let basis = store.compaction_basis(keep_days)?;
    let database = database.to_owned();
    Ok(std::thread::Builder::new()
        .name("langspan-compaction".into())
        .spawn(move || match basis.plan_beside(&database) {
            Ok(Ok(plan)) => Ok(plan),
            Ok(Err(Outcome::Error { code, message })) => Err(format!("{code}: {message}")),
            Ok(Err(_)) => Err("the compaction was refused".into()),
            Err(error) => Err(error.to_string()),
        })?)
}

fn failed(detail: &str) {
    log_json(&serde_json::json!({"level":"error","event":"compaction_failed","detail":detail}));
}
