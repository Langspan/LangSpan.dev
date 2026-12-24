//! Refused writes and commits, and landings that did not combine, until the
//! same session gets through or a day passes. Derived from the event log for
//! the swarm view. A refusal without a generation clock anchor is left out.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{AttemptResult, ClockAnchor, Event, RecordedEvent, RefusalKind, SettledOutcome, Turn};

/// Item cap, and expiry window (24 hours).
pub const COLLISIONS_OPEN: usize = 20;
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Collision {
    pub kind: CollisionKind,
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub sessions: Vec<String>,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct CollisionQuery<'a> {
    /// The log, oldest first.
    pub events: &'a [RecordedEvent],
    pub anchors: &'a [ClockAnchor],
    pub now_ms: u64,
}

fn close(tracked: &mut [Option<Collision>], index: Option<usize>) {
    if let Some(entry) = index.and_then(|i| tracked.get_mut(i)) {
        *entry = None;
    }
}

/// The open collisions, newest first. Pure: every time and event is supplied.
pub fn collisions(query: &CollisionQuery<'_>) -> Vec<Collision> {
    let anchors: BTreeMap<u64, &ClockAnchor> =
        query.anchors.iter().map(|a| (a.generation, a)).collect();
    let mut tracked: Vec<Option<Collision>> = Vec::new();
    let mut open: BTreeMap<(&str, &str, CollisionKind, &[String]), usize> = BTreeMap::new();
    let mut landings: BTreeMap<(&str, Option<&str>, &str), usize> = BTreeMap::new();
    let mut turns: BTreeMap<&str, &Turn> = BTreeMap::new();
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
                    continue;
                };
                let wall = anchor.wall(*at_ms);
                let key = (
                    workspace_id.as_str(),
                    session_id.as_str(),
                    kind,
                    paths.as_slice(),
                );
                if let Some(entry) = open.get(&key).and_then(|&i| tracked.get_mut(i)?.as_mut()) {
                    entry.at_ms = wall;
                    continue;
                }
                let mut sessions = vec![session_id.clone()];
                sessions.extend(peer_session_id.clone());
                open.insert(key, tracked.len());
                tracked.push(Some(Collision {
                    kind,
                    workspace_id: workspace_id.clone(),
                    paths: paths.clone(),
                    sessions,
                    at_ms: wall,
                }));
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
                    close(&mut tracked, open.remove(&key));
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
                        close(&mut tracked, landings.remove(&key));
                    }
                    Some(AttemptResult::NotCombinable { paths }) if !paths.is_empty() => {
                        let Some(anchor) = anchors.get(&turn.generation) else {
                            continue;
                        };
                        let wall = anchor.wall(turn.taken_ms);
                        if let Some(entry) = landings
                            .get(&key)
                            .and_then(|&i| tracked.get_mut(i)?.as_mut())
                        {
                            entry.paths.clone_from(paths);
                            entry.at_ms = wall;
                            continue;
                        }
                        landings.insert(key, tracked.len());
                        tracked.push(Some(Collision {
                            kind: CollisionKind::Landing,
                            workspace_id: workspace_id.clone(),
                            paths: paths.clone(),
                            sessions: turn.session_id.iter().cloned().collect(),
                            at_ms: wall,
                        }));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut items: Vec<Collision> = (tracked.into_iter().flatten())
        .filter(|item| query.now_ms < item.at_ms.saturating_add(COLLISION_EXPIRY_MS))
        .collect();
    items.sort_by_key(|item| item.at_ms);
    items.reverse();
    items.truncate(COLLISIONS_OPEN);
    items
}
