use crate::today::Placement;
use crate::{
    Command, Event, Lease, LeaseStatus, Outcome, RecordedEvent, RefusalKind, SemanticClaims, State,
    TodayQuery, WaitResult,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct ConflictReceipt {
    pub after_seq: u64,
    pub at_ms: u64,
    pub waiter: String,
    pub outcome: Outcome,
}

#[derive(Default)]
pub struct ConflictHistory {
    pub receipts: Vec<ConflictReceipt>,
    pub reported: BTreeSet<u64>,
    pub symbol_grants: BTreeMap<String, Command>,
    pub open: Vec<ConflictReceipt>,
}

#[derive(Default)]
struct HeldPath<'a> {
    leases: usize,
    seen: BTreeSet<(&'a str, Option<&'a str>)>,
}

type HolderPath<'a> = (&'a str, Option<&'a str>, &'a str);

#[derive(Default)]
struct Episodes<'a> {
    claims: SemanticClaims,
    leases: BTreeMap<&'a str, &'a Lease>,
    paths: BTreeMap<HolderPath<'a>, HeldPath<'a>>,
    sessions: BTreeMap<&'a str, &'a str>,
}

impl<'a> Episodes<'a> {
    fn lifecycle(&mut self, event: &'a Event, state: &'a State, history: &ConflictHistory) {
        if !history.symbol_grants.is_empty() {
            self.claims.extend([event]);
        }
        match event {
            Event::Booted { .. } => {
                self.leases.clear();
                self.paths.clear();
            }
            Event::SessionRegistered { session } => {
                self.sessions
                    .insert(&session.session_id, &session.workspace_id);
            }
            Event::LeaseGranted { lease } => {
                if let Some(command) = history.symbol_grants.get(&lease.lease_id) {
                    self.claims.record_grant_for(command, lease, |_, _, _| true);
                }
                self.leases.insert(&lease.lease_id, lease);
                for path in &lease.paths {
                    let held = self
                        .paths
                        .entry((&lease.workspace_id, Some(&lease.session_id), path))
                        .or_default();
                    if held.leases == 0 {
                        held.seen.clear();
                    }
                    held.leases += 1;
                }
            }
            Event::LeaseCompleted { lease_id } | Event::LeaseExpired { lease_id } => {
                if let Some(lease) = self
                    .leases
                    .remove(lease_id.as_str())
                    .or_else(|| state.leases().get(lease_id))
                {
                    for path in &lease.paths {
                        let key = (
                            lease.workspace_id.as_str(),
                            Some(lease.session_id.as_str()),
                            path.as_str(),
                        );
                        if let Some(held) = self.paths.get_mut(&key) {
                            held.leases = held.leases.saturating_sub(1);
                            if held.leases == 0 {
                                self.paths.remove(&key);
                            } else {
                                held.seen.retain(|(_, symbol)| {
                                    symbol.is_none_or(|name| {
                                        self.claims.holds_where(
                                            &lease.session_id,
                                            path,
                                            name,
                                            |_| true,
                                        )
                                    })
                                });
                            }
                        }
                        self.paths.remove(&(key.0, None, key.2));
                    }
                }
            }
            Event::WorkspaceMoved { workspace, .. } => self
                .paths
                .retain(|(ws, _, _), _| *ws != workspace.workspace_id),
            Event::WorkspaceRemoved { workspace_id } => {
                self.paths.retain(|(ws, _, _), _| *ws != workspace_id)
            }
            Event::SessionResumed { liveness, .. } => {
                let session = liveness.session_id.as_str();
                self.leases.retain(|_, lease| lease.session_id != session);
                self.paths
                    .retain(|(_, holder, _), _| *holder != Some(session));
            }
            Event::MessageSent { .. } | Event::SessionEnded { .. }
                if !history.symbol_grants.is_empty() =>
            {
                for ((_, holder, path), held) in &mut self.paths {
                    held.seen.retain(|(_, symbol)| {
                        symbol.is_none_or(|name| {
                            holder.is_some_and(|holder| {
                                self.claims.holds_where(holder, path, name, |_| true)
                            })
                        })
                    });
                }
            }
            _ => {}
        }
    }

    fn first(
        &mut self,
        workspace: &'a str,
        holder: Option<&'a str>,
        path: &'a str,
        waiter: &'a str,
        symbol: Option<&'a str>,
    ) -> u32 {
        let held = self.paths.entry((workspace, holder, path)).or_default();
        u32::from(held.seen.insert((waiter, symbol)))
    }

    fn receipt(&mut self, receipt: &'a ConflictReceipt, workspace: &'a str) -> u32 {
        let waiter = receipt.waiter.as_str();
        match &receipt.outcome {
            Outcome::Conflict { holders, .. } => holders
                .iter()
                .map(|holder| {
                    holder
                        .paths
                        .iter()
                        .map(|path| {
                            self.first(workspace, Some(&holder.session_id), path, waiter, None)
                        })
                        .sum::<u32>()
                })
                .sum(),
            Outcome::SemanticConflict {
                holder_session_id,
                holder_scope,
                symbol,
                ..
            } => self.first(
                workspace,
                Some(holder_session_id),
                holder_scope,
                waiter,
                Some(symbol),
            ),
            _ => 0,
        }
    }

    fn seed_open(&mut self, state: &'a State, events: &'a [RecordedEvent]) {
        let granted: BTreeSet<&str> = events
            .iter()
            .filter_map(|record| match &record.event {
                Event::LeaseGranted { lease } => Some(lease.lease_id.as_str()),
                _ => None,
            })
            .collect();
        for lease in state.leases().values() {
            if lease.status != LeaseStatus::Active || granted.contains(lease.lease_id.as_str()) {
                continue;
            }
            for path in &lease.paths {
                self.paths
                    .entry((
                        lease.workspace_id.as_str(),
                        Some(lease.session_id.as_str()),
                        path.as_str(),
                    ))
                    .or_default()
                    .leases += 1;
            }
        }
    }

    fn open_count(
        &mut self,
        state: &'a State,
        query: &TodayQuery<'a>,
        history: &'a ConflictHistory,
        ours: &impl Fn(Option<&str>) -> bool,
    ) -> u32 {
        self.seed_open(state, query.events);
        let generation = query.anchor.map(|anchor| anchor.generation);
        let placement = Placement::new(query.anchor);
        let window = query.window.from_ms..=query.window.to_ms;
        let mut total = 0u32;
        for receipt in &history.open {
            let workspace = self
                .sessions
                .get(receipt.waiter.as_str())
                .copied()
                .or_else(|| {
                    state
                        .sessions()
                        .get(&receipt.waiter)
                        .map(|session| session.workspace_id.as_str())
                });
            if let Some(workspace) = workspace.filter(|id| ours(Some(id))) {
                let new = self.receipt(receipt, workspace);
                if generation
                    .and_then(|generation| placement.wall_of(receipt.at_ms, generation))
                    .is_some_and(|wall| window.contains(&wall))
                {
                    total = total.saturating_add(new);
                }
            }
        }
        total
    }

    fn legacy(&mut self, event: &'a Event) -> Option<(u32, &'a str, u64, u64)> {
        let (Event::WriteRefused {
            kind: RefusalKind::Conflict,
            workspace_id,
            session_id,
            paths,
            peer_session_id: holder,
            at_ms,
            generation,
            ..
        }
        | Event::WriteWaited {
            result: WaitResult::Admitted,
            workspace_id,
            session_id,
            paths,
            holder_session_id: holder,
            at_ms,
            generation,
            ..
        }) = event
        else {
            return None;
        };
        let count = paths
            .iter()
            .map(|path| self.first(workspace_id, holder.as_deref(), path, session_id, None))
            .sum();
        Some((count, workspace_id, *at_ms, *generation))
    }
}

pub(super) fn count(
    state: &State,
    query: &TodayQuery<'_>,
    ours: impl Fn(Option<&str>) -> bool,
    history: &ConflictHistory,
) -> u32 {
    let mut episodes = Episodes::default();
    let mut placement = Placement::new(query.anchor);
    let mut generation = query.anchor.map(|a| a.generation);
    let mut receipts = history.receipts.iter().peekable();
    let window = query.window.from_ms..=query.window.to_ms;
    let mut total = episodes.open_count(state, query, history, &ours);
    for record in query.events {
        let event = &record.event;
        placement.place(event);
        if let Event::ClockAnchored { anchor } = event {
            generation = Some(anchor.generation);
        }
        episodes.lifecycle(event, state, history);
        if !history.reported.contains(&record.seq)
            && let Some((new, workspace, at, generation)) = episodes.legacy(event)
            && ours(Some(workspace))
            && placement
                .wall_of(at, generation)
                .is_some_and(|wall| window.contains(&wall))
        {
            total = total.saturating_add(new);
        }
        while let Some(receipt) = receipts.next_if(|r| r.after_seq <= record.seq) {
            let workspace = episodes
                .sessions
                .get(receipt.waiter.as_str())
                .copied()
                .or_else(|| {
                    state
                        .sessions()
                        .get(&receipt.waiter)
                        .map(|s| s.workspace_id.as_str())
                });
            if let Some(workspace) = workspace.filter(|id| ours(Some(id))) {
                let new = episodes.receipt(receipt, workspace);
                if generation
                    .and_then(|g| placement.wall_of(receipt.at_ms, g))
                    .is_some_and(|wall| window.contains(&wall))
                {
                    total = total.saturating_add(new);
                }
            }
        }
    }
    total
}
