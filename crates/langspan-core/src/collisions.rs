//! Queue of collided work to reconcile (roadmap B19), derived from the event log:
//! refused writes/commits and uncombinable landings stay open until resolved or
//! expired after a day. Refusals without a generation clock anchor count as `undated`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    AttemptResult, ClockAnchor, Event, RecordedEvent, RefusalKind, SettledOutcome, Turn, is_zero,
};

/// Open and closed item caps, and open-item expiry window (24 hours).
pub const COLLISIONS_OPEN: usize = 20;
pub const COLLISIONS_CLOSED: usize = 20;
pub const COLLISION_EXPIRY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CollisionKind {
    Conflict,
    Stale,
    UnreadLines,
    Commit,
    Landing,
}

impl CollisionKind {
    /// `None` for `LandingHeld` (waits on branch) and `RenameHeld` (one-shot hold).
    fn of(kind: RefusalKind) -> Option<Self> {
        match kind {
            RefusalKind::Conflict => Some(Self::Conflict),
            RefusalKind::StaleBase => Some(Self::Stale),
            RefusalKind::UnreadLines => Some(Self::UnreadLines),
            RefusalKind::CommitHeld => Some(Self::Commit),
            RefusalKind::LandingHeld | RefusalKind::RenameHeld => None,
        }
    }
}

impl AttemptResult {
    /// Sorted, deduplicated valid conflict paths, capped at `MAX_CONFLICT_PATHS`.
    pub fn not_combinable(paths: &[String]) -> Self {
        let mut paths: Vec<String> = paths
            .iter()
            .filter(|p| crate::validate_relative_path(p).is_ok())
            .cloned()
            .collect();
        paths.sort();
        paths.dedup();
        paths.truncate(crate::validate::MAX_CONFLICT_PATHS);
        Self::NotCombinable { paths }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CollisionState {
    Open,
    Resolved,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Collision {
    pub id: String,
    pub kind: CollisionKind,
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub sessions: Vec<String>,
    pub at_ms: u64,
    pub state: CollisionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CollisionQuery<'a> {
    /// The log, oldest first.
    pub events: &'a [RecordedEvent],
    pub anchors: &'a [ClockAnchor],
    pub now_ms: u64,
    pub open_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollisionList {
    pub items: Vec<Collision>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_open: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub undated: u32,
}

impl CollisionList {
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.omitted_open == 0 && self.undated == 0
    }
}

fn mark_resolved(tracked: &mut [Collision], index: Option<usize>) {
    if let Some(entry) = index.and_then(|i| tracked.get_mut(i)) {
        entry.state = CollisionState::Resolved;
    }
}

/// Derive the collision list from the event log. Pure: every time and event is supplied.
pub fn collisions(query: &CollisionQuery<'_>) -> CollisionList {
    let anchors: BTreeMap<u64, &ClockAnchor> =
        query.anchors.iter().map(|a| (a.generation, a)).collect();
    let mut tracked: Vec<Collision> = Vec::new();
    let mut open: BTreeMap<(&str, &str, CollisionKind, &[String]), usize> = BTreeMap::new();
    let mut landings: BTreeMap<(&str, Option<&str>, &str), usize> = BTreeMap::new();
    let mut turns: BTreeMap<&str, &Turn> = BTreeMap::new();
    let mut undated = 0u32;
    for recorded in query.events {
        match &recorded.event {
            Event::WriteRefused {
                session_id,
                workspace_id,
                kind,
                paths,
                peer_session_id,
                at_ms,
                generation,
                ..
            } => {
                let Some(kind) = CollisionKind::of(*kind) else {
                    continue;
                };
                let Some(anchor) = anchors.get(generation) else {
                    undated = undated.saturating_add(1);
                    continue;
                };
                let wall = anchor.wall(*at_ms);
                let key = (
                    workspace_id.as_str(),
                    session_id.as_str(),
                    kind,
                    paths.as_slice(),
                );
                if let Some(entry) = open.get(&key).and_then(|&i| tracked.get_mut(i)) {
                    entry.at_ms = wall;
                    continue;
                }
                let mut sessions = vec![session_id.clone()];
                sessions.extend(peer_session_id.clone());
                open.insert(key, tracked.len());
                tracked.push(Collision {
                    id: format!("c-{}", recorded.seq),
                    kind,
                    workspace_id: workspace_id.clone(),
                    paths: paths.clone(),
                    sessions,
                    at_ms: wall,
                    state: CollisionState::Open,
                    resolved_by: None,
                });
            }
            Event::RefusalSettled {
                session_id,
                workspace_id,
                kind,
                paths,
                outcome: SettledOutcome::RetriedAdmitted,
                ..
            } => {
                if let Some(kind) = CollisionKind::of(*kind) {
                    let key = (
                        workspace_id.as_str(),
                        session_id.as_str(),
                        kind,
                        paths.as_slice(),
                    );
                    mark_resolved(&mut tracked, open.remove(&key));
                }
            }
            Event::CollisionResolved {
                workspace_id,
                collision_id,
                session_id,
            } => {
                if let Some(index) = tracked
                    .iter()
                    .position(|item| item.id == *collision_id && item.workspace_id == *workspace_id)
                {
                    if let Some(entry) = tracked.get_mut(index) {
                        entry.state = CollisionState::Resolved;
                        entry.resolved_by.clone_from(session_id);
                    }
                    open.retain(|_, &mut open_index| open_index != index);
                    landings.retain(|_, &mut open_index| open_index != index);
                }
            }
            Event::TurnTaken { turn } => {
                turns.insert(&turn.turn_id, turn);
            }
            Event::TurnReleased {
                workspace_id,
                onto,
                turn_id,
                attempts,
            } => {
                let Some(turn) = turns.remove(turn_id.as_str()) else {
                    continue;
                };
                let key = (
                    workspace_id.as_str(),
                    turn.session_id.as_deref(),
                    onto.as_str(),
                );
                match attempts.last().map(|last| &last.result) {
                    Some(AttemptResult::Landed {}) => {
                        mark_resolved(&mut tracked, landings.remove(&key));
                    }
                    Some(AttemptResult::NotCombinable { paths }) if !paths.is_empty() => {
                        let Some(anchor) = anchors.get(&turn.generation) else {
                            undated = undated.saturating_add(1);
                            continue;
                        };
                        let wall = anchor.wall(turn.taken_ms);
                        if let Some(entry) = landings.get(&key).and_then(|&i| tracked.get_mut(i)) {
                            entry.paths.clone_from(paths);
                            entry.at_ms = wall;
                            continue;
                        }
                        landings.insert(key, tracked.len());
                        tracked.push(Collision {
                            id: format!("c-{}", recorded.seq),
                            kind: CollisionKind::Landing,
                            workspace_id: workspace_id.clone(),
                            paths: paths.clone(),
                            sessions: turn.session_id.iter().cloned().collect(),
                            at_ms: wall,
                            state: CollisionState::Open,
                            resolved_by: None,
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    listed(query, tracked, undated)
}

fn listed(query: &CollisionQuery<'_>, tracked: Vec<Collision>, undated: u32) -> CollisionList {
    let mut open_items = Vec::new();
    let mut closed = Vec::new();
    for mut item in tracked {
        if item.state == CollisionState::Open
            && query.now_ms >= item.at_ms.saturating_add(COLLISION_EXPIRY_MS)
        {
            item.state = CollisionState::Expired;
        }
        if item.state == CollisionState::Open {
            open_items.push(item);
        } else if !query.open_only {
            closed.push(item);
        }
    }
    let newest = |a: &Collision, b: &Collision| (b.at_ms, &b.id).cmp(&(a.at_ms, &a.id));
    open_items.sort_by(newest);
    closed.sort_by(newest);
    let omitted_open =
        u32::try_from(open_items.len().saturating_sub(COLLISIONS_OPEN)).unwrap_or(u32::MAX);
    open_items.truncate(COLLISIONS_OPEN);
    closed.truncate(COLLISIONS_CLOSED);
    open_items.extend(closed);
    CollisionList {
        items: open_items,
        omitted_open,
        undated,
    }
}
