//! What a session did after a refusal (roadmap H9), derived from the event log
//! for the coordination report. Each edit refusal opens one pending outcome per
//! `(session, workspace, kind, paths)` and settles once from recorded events.
//!
//! Runs in the store worker, so every event costs bounded index lookups (by
//! session+path, holder+path, and deadline) rather than scanning pending items.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Event, LeaseRelation, RefusalKind, SHELL_TOOL, SourceOrigin, ToolResult};

/// How long a refused session has to write a refused path before settling `abandoned` (30 min).
pub const REFUSAL_WINDOW_MS: u64 = 30 * 60_000;

/// Map key for unsettled refusals in `ReportCounts::refusal_outcomes` (not an outcome).
pub const PENDING: &str = "pending";

/// How a refusal was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalOutcome {
    /// Reported a read of a refused path then wrote one, or wrote with a different call.
    Adapted,
    /// Wrote a refused path with a matching digest or shell command, with no read between.
    RetriedUnchanged,
    /// Conflict: holder's admissions of the refused paths ended, then the session wrote one.
    Waited,
    /// No write of the paths within `REFUSAL_WINDOW_MS`, or the session ended first.
    Abandoned,
    /// Host reports no reads (Codex) and the write had a matching digest or was a shell command.
    UnknownRead,
    /// Events cannot tell (missing call digest, or conflict holder's admission not in log).
    Unknown,
}

impl RefusalOutcome {
    /// Wire name of this outcome.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Adapted => "adapted",
            Self::RetriedUnchanged => "retried_unchanged",
            Self::Waited => "waited",
            Self::Abandoned => "abandoned",
            Self::UnknownRead => "unknown_read",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    workspace_id: String,
    kind: RefusalKind,
    paths: BTreeSet<String>,
}

#[derive(Default)]
struct Pending {
    digests: BTreeSet<String>,
    digest_missing: bool,
    peer: Option<String>,
    holder_known: bool,
    holder_ended: bool,
    read: bool,
    reads_reported: bool,
    deadline_ms: u64,
}

impl Pending {
    /// Outcome when a refused path of `kind` is written (`digest` is `None` for shell).
    fn written(&self, kind: RefusalKind, digest: Option<&str>) -> RefusalOutcome {
        if kind == RefusalKind::Conflict {
            if !self.holder_known {
                return RefusalOutcome::Unknown;
            }
            if self.holder_ended {
                return RefusalOutcome::Waited;
            }
        }
        if self.read {
            return RefusalOutcome::Adapted;
        }
        let unchanged = if self.reads_reported {
            RefusalOutcome::RetriedUnchanged
        } else {
            RefusalOutcome::UnknownRead
        };
        match digest {
            None => unchanged,
            Some(digest) if self.digests.contains(digest) => unchanged,
            Some(_) if self.digest_missing => RefusalOutcome::Unknown,
            Some(_) => RefusalOutcome::Adapted,
        }
    }
}

type SessionPath = (String, String);

/// Settles refusals in log order using bounded per-path and deadline indexes.
#[derive(Default)]
pub(crate) struct Settler {
    window_ms: u64,
    pending: BTreeMap<String, BTreeMap<GroupKey, Pending>>,
    by_path: BTreeMap<SessionPath, BTreeSet<GroupKey>>,
    by_holder: BTreeMap<SessionPath, BTreeSet<(String, GroupKey)>>,
    deadlines: BTreeSet<(u64, String, GroupKey)>,
    leases: BTreeMap<String, (String, Vec<String>)>,
    held: BTreeMap<SessionPath, u32>,
    settled: BTreeMap<String, BTreeMap<&'static str, u32>>,
}

fn key(session: &str, path: &str) -> SessionPath {
    (session.to_owned(), path.to_owned())
}

fn unindex<K: Ord, V: Ord>(index: &mut BTreeMap<K, BTreeSet<V>>, at: K, value: &V) {
    if let Some(set) = index.get_mut(&at) {
        set.remove(value);
        if set.is_empty() {
            index.remove(&at);
        }
    }
}

impl Settler {
    pub(crate) fn new(window_ms: u64) -> Self {
        Self {
            window_ms,
            ..Self::default()
        }
    }

    fn settle(&mut self, session: &str, outcome: RefusalOutcome) {
        let count = self
            .settled
            .entry(session.into())
            .or_default()
            .entry(outcome.name())
            .or_default();
        *count = count.saturating_add(1);
    }

    fn holds(&self, session: &str, path: &str) -> bool {
        self.held.contains_key(&key(session, path))
    }

    fn unhold(&mut self, holder: &str, paths: &[String]) {
        for path in paths {
            let at = key(holder, path);
            if let Some(count) = self.held.get_mut(&at) {
                *count -= 1;
                if *count == 0 {
                    self.held.remove(&at);
                }
            }
        }
    }

    fn remove(&mut self, session: &str, group: &GroupKey) -> Option<Pending> {
        let groups = self.pending.get_mut(session)?;
        let pending = groups.remove(group)?;
        if groups.is_empty() {
            self.pending.remove(session);
        }
        for path in &group.paths {
            unindex(&mut self.by_path, key(session, path), group);
        }
        if let (true, Some(peer)) = (pending.holder_known, pending.peer.as_deref()) {
            let entry = (session.to_owned(), group.clone());
            for path in &group.paths {
                unindex(&mut self.by_holder, key(peer, path), &entry);
            }
        }
        self.deadlines
            .remove(&(pending.deadline_ms, session.to_owned(), group.clone()));
        Some(pending)
    }

    fn touching<'a>(
        &self,
        session: &str,
        paths: impl IntoIterator<Item = &'a String>,
    ) -> BTreeSet<GroupKey> {
        paths
            .into_iter()
            .filter_map(|path| self.by_path.get(&key(session, path)))
            .flatten()
            .cloned()
            .collect()
    }

    /// Update `holder_ended` for conflicts waiting on `holder` over any of `paths`.
    fn set_holder_ended(&mut self, holder: &str, paths: &[String], ended: bool) {
        let waiting: BTreeSet<(String, GroupKey)> = paths
            .iter()
            .filter_map(|path| self.by_holder.get(&key(holder, path)))
            .flatten()
            .cloned()
            .collect();
        for (session, group) in waiting {
            if ended && group.paths.iter().any(|path| self.holds(holder, path)) {
                continue;
            }
            if let Some(pending) = self
                .pending
                .get_mut(&session)
                .and_then(|groups| groups.get_mut(&group))
            {
                pending.holder_ended = ended;
            }
        }
    }

    /// Settle `abandoned` every refusal whose deadline is at or before `wall_ms`.
    pub(crate) fn expire(&mut self, wall_ms: u64) {
        while let Some((deadline_ms, session, group)) = self.deadlines.first().cloned() {
            if deadline_ms > wall_ms {
                break;
            }
            if self.remove(&session, &group).is_some() {
                self.settle(&session, RefusalOutcome::Abandoned);
            } else {
                self.deadlines.remove(&(deadline_ms, session, group));
            }
        }
    }

    fn write(&mut self, session: &str, workspace: &str, paths: &[String], digest: Option<&str>) {
        for group in self.touching(session, paths) {
            if group.workspace_id == workspace
                && let Some(pending) = self.remove(session, &group)
            {
                self.settle(session, pending.written(group.kind, digest));
            }
        }
    }

    fn lease_ended(&mut self, lease_id: &str) {
        if let Some((holder, paths)) = self.leases.remove(lease_id) {
            self.unhold(&holder, &paths);
            self.set_holder_ended(&holder, &paths, true);
        }
    }

    /// Fold one event at `wall_ms` (`None` means undated and settles nothing).
    pub(crate) fn observe(&mut self, event: &Event, wall_ms: Option<u64>) {
        if let Some(wall_ms) = wall_ms {
            self.expire(wall_ms);
        }
        match event {
            Event::LeaseGranted { lease } => {
                for path in &lease.paths {
                    *self.held.entry(key(&lease.session_id, path)).or_default() += 1;
                }
                self.set_holder_ended(&lease.session_id, &lease.paths, false);
                if let Some((holder, replaced)) = self.leases.insert(
                    lease.lease_id.clone(),
                    (lease.session_id.clone(), lease.paths.clone()),
                ) {
                    self.unhold(&holder, &replaced);
                }
                // A manual `admit` is not a write.
                if let (Some(operation), Some(_)) = (&lease.operation, wall_ms) {
                    self.write(
                        &lease.session_id,
                        &lease.workspace_id,
                        &lease.paths,
                        Some(&operation.input_digest),
                    );
                }
            }
            Event::Booted { .. } => {
                for id in self.leases.keys().cloned().collect::<Vec<_>>() {
                    self.lease_ended(&id);
                }
            }
            Event::LeaseCompleted { lease_id } | Event::LeaseExpired { lease_id } => {
                self.lease_ended(lease_id);
            }
            Event::OperationObserved { observation }
                if wall_ms.is_some()
                    && observation.tool == SHELL_TOOL
                    && observation.result == ToolResult::Succeeded
                    && matches!(
                        observation.lease_relation,
                        LeaseRelation::NotAdmitted
                            | LeaseRelation::ScopeMismatch
                            | LeaseRelation::InputMismatch
                    ) =>
            {
                self.write(
                    &observation.session_id,
                    &observation.workspace_id,
                    &observation.paths,
                    None,
                );
            }
            Event::SourceObserved {
                session_id,
                files,
                origin: SourceOrigin::Read,
                ..
            } if wall_ms.is_some() => {
                let groups = self.touching(session_id, files.iter().map(|f| &f.path));
                if let Some(pending) = self.pending.get_mut(session_id) {
                    for group in groups {
                        if let Some(p) = pending.get_mut(&group) {
                            p.read = true;
                        }
                    }
                }
            }
            // Ending a session releases no admissions; only its own refusals settle.
            Event::SessionEnded { session_id } if wall_ms.is_some() => {
                let groups: Vec<_> = self
                    .pending
                    .get(session_id)
                    .map(|g| g.keys().cloned().collect())
                    .unwrap_or_default();
                for group in groups {
                    self.remove(session_id, &group);
                    self.settle(session_id, RefusalOutcome::Abandoned);
                }
            }
            _ => {}
        }
    }

    /// Open or join a pending outcome for a counted edit `WriteRefused` at `wall_ms`.
    pub(crate) fn open(&mut self, refusal: &Event, reads_reported: bool, wall_ms: u64) {
        let Event::WriteRefused {
            session_id: session,
            workspace_id,
            kind,
            paths,
            peer_session_id: peer,
            input_digest: digest,
            ..
        } = refusal
        else {
            return;
        };
        let (kind, peer, digest) = (*kind, peer.as_deref(), digest.as_deref());
        if kind.reported() || paths.is_empty() {
            return;
        }
        let group = GroupKey {
            workspace_id: workspace_id.clone(),
            kind,
            paths: paths.iter().cloned().collect(),
        };
        let holder_known =
            peer.is_some_and(|peer| group.paths.iter().any(|path| self.holds(peer, path)));
        let deadline_ms = wall_ms.saturating_add(self.window_ms);
        let mut pending = self.remove(session, &group).unwrap_or_else(|| Pending {
            reads_reported,
            ..Pending::default()
        });
        match digest {
            Some(digest) => {
                pending.digests.insert(digest.into());
            }
            None => pending.digest_missing = true,
        }
        if kind == RefusalKind::Conflict {
            pending.peer = peer.map(str::to_owned);
            pending.holder_known = holder_known;
            pending.holder_ended = false;
        }
        pending.read = false;
        pending.deadline_ms = deadline_ms;
        for path in &group.paths {
            self.by_path
                .entry(key(session, path))
                .or_default()
                .insert(group.clone());
        }
        if let (true, Some(peer)) = (pending.holder_known, pending.peer.as_deref()) {
            for path in &group.paths {
                self.by_holder
                    .entry(key(peer, path))
                    .or_default()
                    .insert((session.clone(), group.clone()));
            }
        }
        self.deadlines
            .insert((deadline_ms, session.clone(), group.clone()));
        self.pending
            .entry(session.clone())
            .or_default()
            .insert(group, pending);
    }

    /// Expire past `to_ms` and return per-session outcome counts (with remaining as `PENDING`).
    pub(crate) fn finish(mut self, to_ms: u64) -> BTreeMap<String, BTreeMap<&'static str, u32>> {
        self.expire(to_ms);
        for (session, groups) in self.pending {
            if !groups.is_empty() {
                let count = self
                    .settled
                    .entry(session)
                    .or_default()
                    .entry(PENDING)
                    .or_default();
                *count = count.saturating_add(u32::try_from(groups.len()).unwrap_or(u32::MAX));
            }
        }
        self.settled
    }
}
