//! A queue of collided work to reconcile (roadmap B19), read from the event
//! log: each refused write or held commit is an item, open until the refused
//! session's later write of the same paths is admitted, and expired after a
//! day without that. A landing whose last attempt did not combine is an item
//! too, open until the same session lands onto the same target. Nothing is
//! stored: the items are derived, so none is lost when the daemon is down.
//!
//! Times of events are on the daemon's clock, which restarts at zero on a
//! reboot; a `ClockAnchored` event per generation places them on the wall
//! clock. A refusal of a generation without an anchor has no wall time and is
//! counted as `undated`, never listed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    AttemptResult, ClockAnchor, Event, RecordedEvent, RefusalKind, SettledOutcome, Turn, is_zero,
};

/// Open items one list shows; the rest are counted in `omitted_open`.
pub const COLLISIONS_OPEN: usize = 20;
/// Resolved and expired items one list shows, newest first.
pub const COLLISIONS_CLOSED: usize = 20;
/// How long an item stays open without a resolving write.
pub const COLLISION_EXPIRY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CollisionKind {
    /// Another session held one of the paths.
    Conflict,
    /// A file changed after the session last read it.
    Stale,
    /// The edit would have changed lines another session wrote, unread.
    UnreadLines,
    /// A commit would have taken another live session's changes.
    Commit,
    /// A landing could not combine its branch with the target.
    Landing,
}

impl CollisionKind {
    /// None for a landing held while the line is stopped: it waits on the
    /// integration branch, not on another session. None for a rename held
    /// once: its repeat goes through, with no write it waits for.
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
    /// A `NotCombinable` result naming the first `MAX_CONFLICT_PATHS` (64)
    /// of Git's conflicting paths that are valid file keys, sorted and unique.
    pub fn not_combinable(paths: &[String]) -> Self {
        let mut paths: Vec<String> = paths
            .iter()
            .filter(|path| crate::validate_relative_path(path).is_ok())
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
    /// `c-` and the sequence number of the refusal that opened it.
    pub id: String,
    pub kind: CollisionKind,
    pub workspace_id: String,
    pub paths: Vec<String>,
    /// The refused session first, then the session the refusal names.
    pub sessions: Vec<String>,
    /// Wall time of the latest refusal of the item, in milliseconds since
    /// the Unix epoch.
    pub at_ms: u64,
    pub state: CollisionState,
    /// The session that marked it resolved by hand; absent when the owner's
    /// terminal did, and for an item a later write resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CollisionQuery<'a> {
    /// The log, oldest first.
    pub events: &'a [RecordedEvent],
    pub anchors: &'a [ClockAnchor],
    /// Wall time now, in milliseconds since the Unix epoch.
    pub now_ms: u64,
    /// Leave resolved and expired items out.
    pub open_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollisionList {
    /// Open items first, then the closed ones, each newest first.
    pub items: Vec<Collision>,
    /// Open items left out after `COLLISIONS_OPEN`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_open: u32,
    /// Refusals of a generation with no wall time, not listed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub undated: u32,
}

impl CollisionList {
    /// Nothing to reconcile and nothing left out.
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.omitted_open == 0 && self.undated == 0
    }
}

/// The collisions the log holds. Pure: every time and event is supplied.
pub fn collisions(query: &CollisionQuery<'_>) -> CollisionList {
    let anchors: BTreeMap<u64, &ClockAnchor> = query
        .anchors
        .iter()
        .map(|anchor| (anchor.generation, anchor))
        .collect();
    let mut tracked: Vec<Collision> = Vec::new();
    // The open item of a (workspace, session, kind, paths): a repeat of the
    // refusal updates it instead of opening another.
    let mut open: BTreeMap<(String, String, CollisionKind, Vec<String>), usize> = BTreeMap::new();
    // The open `landing` item of a (workspace, landing session, target), and
    // the turns taken: a released turn names only its turn ID.
    let mut landings: BTreeMap<(String, Option<String>, String), usize> = BTreeMap::new();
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
                    workspace_id.clone(),
                    session_id.clone(),
                    kind,
                    paths.clone(),
                );
                if let Some(entry) = open.get(&key).and_then(|index| tracked.get_mut(*index)) {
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
                let Some(kind) = CollisionKind::of(*kind) else {
                    continue;
                };
                let key = (
                    workspace_id.clone(),
                    session_id.clone(),
                    kind,
                    paths.clone(),
                );
                if let Some(entry) = open.remove(&key).and_then(|index| tracked.get_mut(index)) {
                    entry.state = CollisionState::Resolved;
                }
            }
            Event::CollisionResolved {
                workspace_id,
                collision_id,
                session_id,
            } => {
                let found = tracked.iter().position(|item| {
                    item.id == *collision_id && item.workspace_id == *workspace_id
                });
                if let Some(index) = found {
                    if let Some(entry) = tracked.get_mut(index) {
                        entry.state = CollisionState::Resolved;
                        entry.resolved_by.clone_from(session_id);
                    }
                    // A later refusal of the same work opens a new item.
                    open.retain(|_, open_index| *open_index != index);
                    landings.retain(|_, open_index| *open_index != index);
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
                let key = (workspace_id.clone(), turn.session_id.clone(), onto.clone());
                match attempts.last().map(|last| &last.result) {
                    Some(AttemptResult::Landed {}) => {
                        let open = landings.remove(&key);
                        if let Some(entry) = open.and_then(|index| tracked.get_mut(index)) {
                            entry.state = CollisionState::Resolved;
                        }
                    }
                    Some(AttemptResult::NotCombinable { paths }) if !paths.is_empty() => {
                        let Some(anchor) = anchors.get(&turn.generation) else {
                            undated = undated.saturating_add(1);
                            continue;
                        };
                        let wall = anchor.wall(turn.taken_ms);
                        let open = landings.get(&key).copied();
                        if let Some(entry) = open.and_then(|index| tracked.get_mut(index)) {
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

/// The tracked items as one list: those open for a day expire, then open
/// items first and closed ones after, each newest first and bounded.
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
    open_items.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
    closed.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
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
