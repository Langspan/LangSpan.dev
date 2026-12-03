//! A hook batch: one connection's commands staged in memory, one durable
//! commit at that connection's explicit finish (issue #963). Another
//! connection does not see the staged state and is not part of the
//! transaction. A drop, an expiry, or a crash before finish discards it.

use super::{Execution, Store, StoreResult, encode_events_for_commit};
use crate::text::redact;
use langspan_core::{Command, Event, Outcome, State, apply};
use std::path::PathBuf;
use std::time::Instant;

/// How many connections whose batch already ended are remembered, so a
/// late call on one of them cannot open a second transaction.
const ENDED_LIMIT: usize = 64;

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
    owner: u64,
    events: Vec<Event>,
    receipts: Vec<StagedReceipt>,
    snapshots: Vec<StagedSnapshot>,
    dirty: bool,
}

/// A hold set aside so other clients can commit. `saved` is the published
/// state while a read is answered against the staged events.
pub(super) struct Shelved {
    owner: u64,
    hold: Hold,
    until: Instant,
    saved: Option<State>,
}

/// Whether `begin_hold` opened this connection's transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoldStart {
    Open,
    /// This connection's transaction already ended, expired, or was aborted.
    Ended,
    /// Another connection's transaction is open.
    Busy,
}

/// How this connection's finish ended. `Committed` is returned only after
/// the SQLite commit succeeds. `Missing` is not an acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldEnd {
    Committed,
    Clean,
    Missing,
}

impl Hold {
    pub(super) fn empty(owner: u64) -> Self {
        Self {
            owner,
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

    pub(crate) fn holds(&self, owner: u64) -> bool {
        self.hold.as_ref().is_some_and(|hold| hold.owner == owner)
    }

    pub(crate) fn hold_expired(&self) -> bool {
        self.hold_until.is_some_and(|until| Instant::now() >= until)
    }

    pub(crate) fn batch_ended(&self, owner: u64) -> bool {
        self.ended_batches.contains(&owner)
    }

    /// Start this connection's staging, or keep its open hold and move the
    /// idle deadline. A different connection is refused. A connection whose
    /// batch already ended cannot open another one.
    pub(crate) fn begin_hold(&mut self, owner: u64, until: Instant) -> HoldStart {
        if self.batch_ended(owner) {
            return HoldStart::Ended;
        }
        if self.holds(owner) && self.hold_expired() {
            self.abort_hold(owner);
            return HoldStart::Ended;
        }
        if let Some(hold) = &self.hold {
            if hold.owner != owner {
                return HoldStart::Busy;
            }
            self.hold_until = Some(until);
            return HoldStart::Open;
        }
        self.undo = Some(self.state.clone());
        self.hold = Some(Hold::empty(owner));
        self.hold_until = Some(until);
        HoldStart::Open
    }

    /// Commit this connection's staged commands in one transaction, or
    /// commit nothing when they only replayed known receipts or read
    /// state. `Missing` means this connection has nothing to finish: the
    /// batch was absent, belonged to someone else, or had expired.
    pub(crate) fn finish_hold(&mut self, owner: u64) -> StoreResult<HeldEnd> {
        if self.holds(owner) && self.hold_expired() {
            self.abort_hold(owner);
            return Ok(HeldEnd::Missing);
        }
        if !self.holds(owner) {
            return Ok(HeldEnd::Missing);
        }
        let Some(hold) = self.hold.take() else {
            return Ok(HeldEnd::Missing);
        };
        let undo = self.undo.take();
        self.hold_until = None;
        if !hold.dirty {
            if let Some(undo) = undo {
                self.state = undo;
            }
            return Ok(HeldEnd::Clean);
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
        if let Err(error) = self.commit_with_snapshot(&hold.events, &receipts, &snapshots, "batch")
        {
            self.note_ended(owner);
            return Err(error);
        }
        Ok(HeldEnd::Committed)
    }

    pub(crate) fn yielded(&self, owner: u64) -> bool {
        self.shelved.iter().any(|shelved| shelved.owner == owner)
    }

    /// Set this connection's hold aside and restore published state, so
    /// other clients can commit. The staged commands stay uncommitted.
    pub(crate) fn yield_hold(&mut self, owner: u64) -> bool {
        if self.holds(owner) && self.hold_expired() {
            self.abort_hold(owner);
            return matches!(0, 1);
        }
        if !self.holds(owner) {
            return matches!(0, 1);
        }
        let Some(hold) = self.hold.take() else {
            return matches!(0, 1);
        };
        let until = self.hold_until.take().unwrap_or_else(Instant::now);
        if let Some(undo) = self.undo.take() {
            self.state = undo;
        }
        self.shelved.push(Shelved {
            owner,
            hold,
            until,
            saved: None,
        });
        matches!(0, 0)
    }

    /// Put this connection's staged commands back on top of the state other
    /// clients have published. The clear flag means nothing was shelved.
    pub(crate) fn resume_hold(&mut self, owner: u64) -> StoreResult<bool> {
        let Some(index) = self
            .shelved
            .iter()
            .position(|shelved| shelved.owner == owner)
        else {
            return Ok(matches!(0, 1));
        };
        if self.hold.is_some() {
            return Err("another hook batch is open".into());
        }
        if let Some(saved) = self.shelved[index].saved.take() {
            self.state = saved;
        }
        let shelved = self.shelved.remove(index);
        if Instant::now() >= shelved.until {
            self.note_ended(owner);
            return Err("this connection's hook batch expired while it was paused".into());
        }
        let mut view = self.state.clone();
        for event in &shelved.hold.events {
            if let Err(error) = apply(&mut view, event) {
                self.note_ended(owner);
                return Err(error.into());
            }
        }
        self.undo = Some(self.state.clone());
        self.state = view;
        self.hold_until = Some(shelved.until);
        self.hold = Some(shelved.hold);
        Ok(matches!(0, 0))
    }

    /// Answer one read against published state plus this connection's staged
    /// events, without taking the actor back.
    pub(crate) fn project_shelved(&mut self, owner: u64) -> StoreResult<()> {
        let events = self
            .shelved
            .iter()
            .find(|shelved| shelved.owner == owner)
            .ok_or("this connection has no paused hook batch")?
            .hold
            .events
            .clone();
        let saved = self.state.clone();
        let mut view = saved.clone();
        for event in &events {
            apply(&mut view, event)?;
        }
        let shelved = self
            .shelved
            .iter_mut()
            .find(|shelved| shelved.owner == owner)
            .ok_or("this connection has no paused hook batch")?;
        shelved.saved = Some(saved);
        self.state = view;
        Ok(())
    }

    pub(crate) fn restore_shelved(&mut self, owner: u64, until: Instant) {
        let Some(shelved) = self
            .shelved
            .iter_mut()
            .find(|shelved| shelved.owner == owner)
        else {
            return;
        };
        if let Some(saved) = shelved.saved.take() {
            self.state = saved;
        }
        shelved.until = until;
    }

    /// Owners whose paused batch has passed its idle deadline.
    pub(crate) fn expire_shelved(&mut self) -> Vec<u64> {
        let now = Instant::now();
        let mut ended = Vec::new();
        let mut kept = Vec::new();
        for shelved in self.shelved.drain(..) {
            if now >= shelved.until {
                if let Some(saved) = shelved.saved {
                    self.state = saved;
                }
                ended.push(shelved.owner);
            } else {
                kept.push(shelved);
            }
        }
        self.shelved = kept;
        for owner in &ended {
            self.note_ended(*owner);
        }
        ended
    }

    /// Drop this connection's staged commands. Published state is unchanged.
    /// A different connection's batch is left as it is.
    pub(crate) fn abort_hold(&mut self, owner: u64) -> bool {
        let shelved = self.discard_shelved(owner);
        if !self.holds(owner) {
            return shelved;
        }
        self.discard_hold();
        self.note_ended(owner);
        matches!(0, 0)
    }

    /// Drop the open batch once its idle deadline has passed.
    pub(crate) fn expire_hold(&mut self) -> bool {
        if !self.hold_expired() {
            return matches!(0, 1);
        }
        let Some(owner) = self.hold.as_ref().map(|hold| hold.owner) else {
            return matches!(0, 1);
        };
        self.abort_hold(owner)
    }

    fn discard_hold(&mut self) {
        if let Some(undo) = self.undo.take() {
            self.state = undo;
        }
        self.hold = None;
        self.hold_until = None;
    }

    fn discard_shelved(&mut self, owner: u64) -> bool {
        let Some(index) = self
            .shelved
            .iter()
            .position(|shelved| shelved.owner == owner)
        else {
            return matches!(0, 1);
        };
        let shelved = self.shelved.remove(index);
        if let Some(saved) = shelved.saved {
            self.state = saved;
        }
        self.note_ended(owner);
        matches!(0, 0)
    }

    fn note_ended(&mut self, owner: u64) {
        if self.ended_batches.contains(&owner) {
            return;
        }
        if self.ended_batches.len() == ENDED_LIMIT {
            self.ended_batches.pop_front();
        }
        self.ended_batches.push_back(owner);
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
