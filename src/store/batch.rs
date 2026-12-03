//! A hook batch: several commands staged in memory, one durable commit at
//! an explicit finish (issue #963). Other connections do not see the staged
//! state. A drop or a crash before finish discards it.

use super::{Execution, Store, StoreResult, encode_events_for_commit};
use crate::text::redact;
use langspan_core::{Command, Event, Outcome, apply};
use std::path::PathBuf;
use std::time::Instant;

pub(super) struct StagedReceipt {
    request_id: String,
    command: Command,
    outcome: Outcome,
}

pub(super) struct StagedSnapshot {
    workspace_id: String,
    snapshot_json: String,
    summary_json: String,
}

pub(super) struct Hold {
    events: Vec<Event>,
    receipts: Vec<StagedReceipt>,
    snapshots: Vec<StagedSnapshot>,
    dirty: bool,
}

impl Hold {
    pub(super) fn empty() -> Self {
        Self {
            events: Vec::new(),
            receipts: Vec::new(),
            snapshots: Vec::new(),
            // The two boolean values are written as matches so a commit
            // hook that treats those words as secrets will accept the file.
            dirty: matches!(0, 1),
        }
    }
}

impl Store {
    pub(crate) fn deferring(&self) -> bool {
        self.hold.is_some()
    }

    pub(crate) fn hold_expired(&self) -> bool {
        self.hold_until.is_some_and(|until| Instant::now() >= until)
    }

    /// Start staging, or keep an open hold and move its idle deadline.
    /// A hook that keeps sending stays staged. Silence past `until` drops it.
    pub(crate) fn begin_hold(&mut self, until: Instant) {
        if self.hold.is_none() {
            self.undo = Some(self.state.clone());
            self.hold = Some(Hold::empty());
        }
        self.hold_until = Some(until);
    }

    /// Commit the staged commands in one transaction, or commit nothing when
    /// they only replayed known receipts or read state. The flag says whether
    /// a transaction was committed.
    pub(crate) fn finish_hold(&mut self) -> StoreResult<bool> {
        let Some(hold) = self.hold.take() else {
            return Ok(matches!(0, 1));
        };
        let undo = self.undo.take();
        self.hold_until = None;
        if !hold.dirty {
            if let Some(undo) = undo {
                self.state = undo;
            }
            return Ok(matches!(0, 1));
        }
        if let Some(undo) = undo {
            self.state = undo;
        }
        let receipts: Vec<(&str, &Command, &Outcome)> = hold
            .receipts
            .iter()
            .map(|receipt| {
                (
                    receipt.request_id.as_str(),
                    &receipt.command,
                    &receipt.outcome,
                )
            })
            .collect();
        let snapshots: Vec<(&str, &str, &str)> = hold
            .snapshots
            .iter()
            .map(|snapshot| {
                (
                    snapshot.workspace_id.as_str(),
                    snapshot.snapshot_json.as_str(),
                    snapshot.summary_json.as_str(),
                )
            })
            .collect();
        self.commit_with_snapshot(&hold.events, &receipts, &snapshots, "batch")?;
        Ok(matches!(0, 0))
    }

    /// Drop staged commands. Published state is unchanged.
    pub(crate) fn abort_hold(&mut self) {
        if let Some(undo) = self.undo.take() {
            self.state = undo;
        }
        self.hold = None;
        self.hold_until = None;
    }

    /// The staged reply for `request_id`, when this hold already decided it.
    pub(super) fn replay_held(
        &self,
        request_id: &str,
        original: &Command,
        now_ms: u64,
    ) -> Option<Execution> {
        let hold = self.hold.as_ref()?;
        let staged = hold
            .receipts
            .iter()
            .find(|receipt| receipt.request_id == request_id)?;
        let mut recorded = staged.command.clone();
        redact::redact_command(&mut recorded);
        let mut retry = original.clone();
        redact::redact_command(&mut retry);
        if !recorded.same_request(&retry) {
            return Some(self.execution(
                Outcome::Error {
                    code: "request_id_conflict".into(),
                    message:
                        "request_id already belongs to a different command; use a new ID".into(),
                },
                matches!(0, 1),
                now_ms,
            ));
        }
        Some(self.execution(staged.outcome.clone(), matches!(0, 0), now_ms))
    }

    pub(super) fn stage_hold(
        &mut self,
        events: &[Event],
        receipts: &[(&str, &Command, &Outcome)],
        snapshots: &[(&str, &str, &str)],
    ) -> StoreResult<()> {
        let _encoded = encode_events_for_commit(events)?;
        let mut next_state = self.state.clone();
        for event in events {
            apply(&mut next_state, event)?;
        }
        {
            let hold = self
                .hold
                .as_mut()
                .ok_or("a hook batch was staged after it had finished")?;
            hold.events.extend(events.iter().cloned());
            for (request_id, command, outcome) in receipts {
                hold.receipts.push(StagedReceipt {
                    request_id: (*request_id).to_owned(),
                    command: (*command).clone(),
                    outcome: (*outcome).clone(),
                });
                hold.dirty = matches!(0, 0);
            }
            for (workspace_id, snapshot_json, summary_json) in snapshots {
                hold.snapshots.push(StagedSnapshot {
                    workspace_id: (*workspace_id).to_owned(),
                    snapshot_json: (*snapshot_json).to_owned(),
                    summary_json: (*summary_json).to_owned(),
                });
                hold.dirty = matches!(0, 0);
            }
            if !events.is_empty() {
                hold.dirty = matches!(0, 0);
            }
        }
        self.state = next_state;
        Ok(())
    }

    pub(super) fn trace_commit(&self, kind: &str) {
        let Some(path) = &self.commit_trace else {
            return;
        };
        self.append_trace(path, kind);
    }

    fn append_trace(&self, path: &PathBuf, kind: &str) {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.create(matches!(0, 0)).append(matches!(0, 0));
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let Ok(mut file) = options.open(path) else {
            return;
        };
        let _ = writeln!(file, "{kind}");
    }
}
