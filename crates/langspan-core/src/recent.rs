//! What changed recently in a repository, told to a session as it starts
//! (roadmap C3, [ADR 0023](../../../docs/adr/0023-messages-presence-and-session-continuity-after-launch.md)).
//!
//! Derived on request from core state within the current daemon generation's
//! window (restarts never stretch or shift it); nothing new is stored or held,
//! and no prompt text or file content is carried.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    BRIEF_PATHS, CoreError, InterfaceChange, LivenessStatus, Session, State, error, is_false,
    is_zero, status_line::REFUSAL_QUARTER_MS,
};

/// Default window when config names none (4 hours) and its allowed bounds.
pub const RECENT_WINDOW_MS: u64 = 4 * 60 * 60 * 1000;
pub const MIN_RECENT_WINDOW_MS: u64 = 60 * 1000;
pub const MAX_RECENT_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
/// Per-list caps; excess items are counted in `omitted`.
pub const RECENT_CHANGED: usize = 8;
pub const RECENT_INTERFACES: usize = 4;
pub const RECENT_CONTESTED: usize = 4;
pub const RECENT_LEFT: usize = 4;
/// Ended-session candidates proposed before the caller confirms uncommitted lines.
pub const RECENT_LEFT_CANDIDATES: usize = 8;
/// Changes listed per interface notice, at most.
pub const RECENT_NOTICE_CHANGES: usize = 4;
/// Maximum encoded JSON bytes for the section; items that do not fit count in `omitted`.
pub const RECENT_BYTES: usize = 12 * 1024;

/// What changed recently in the asking session's repository.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentChanges {
    pub window_ms: u64,
    /// The asking session's checkout, where `left_uncommitted` is confirmed.
    pub root: String,
    /// Files other sessions edited, most sessions first, then newest.
    pub changed_paths: Vec<ChangedPath>,
    /// Interface changes in this checkout, newest first.
    pub interface_changes: Vec<RecentInterfaceChange>,
    /// Files with a refused write, or edited by two or more sessions.
    pub contested_paths: Vec<ContestedPath>,
    /// Ended sessions of this checkout and the files they edited (confirmed by caller).
    pub left_uncommitted: Vec<LeftUncommitted>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u32,
}

impl RecentChanges {
    pub fn is_empty(&self) -> bool {
        self.changed_paths.is_empty()
            && self.interface_changes.is_empty()
            && self.contested_paths.is_empty()
            && self.left_uncommitted.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangedPath {
    pub path: String,
    pub sessions: u32,
    pub age_ms: u64,
    /// True when every counted edit was in another worktree of this repository.
    #[serde(default, skip_serializing_if = "is_false")]
    pub elsewhere: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentInterfaceChange {
    pub path: String,
    /// The session that last reported editing `path`: a correlation.
    pub by_session: Option<String>,
    pub changes: Vec<InterfaceChange>,
    pub dependents: Vec<String>,
    pub age_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContestedPath {
    pub path: String,
    pub refusals: u32,
    pub sessions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeftUncommitted {
    pub session_id: String,
    /// Files edited within the window, newest first (capped to `BRIEF_PATHS` by caller).
    pub paths: Vec<String>,
    pub age_ms: u64,
}

/// A refused write with its paths, derived from `WriteRefused` and kept in retention snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathRefusal {
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub at_ms: u64,
    pub generation: u64,
    /// Refusals of the same paths before it in its quarter of an hour.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
}

/// Remember a refusal of the current run within the longest window.
pub(crate) fn remember_refusal(
    state: &mut State,
    workspace_id: &str,
    paths: &[String],
    at_ms: u64,
    generation: u64,
) {
    state.path_refusals.retain(|kept| {
        kept.generation == generation && kept.at_ms.saturating_add(MAX_RECENT_WINDOW_MS) >= at_ms
    });
    let again = state.path_refusals.iter_mut().find(|kept| {
        kept.at_ms / REFUSAL_QUARTER_MS == at_ms / REFUSAL_QUARTER_MS
            && kept.workspace_id == workspace_id
            && kept.paths == paths
    });
    if let Some(again) = again {
        again.at_ms = at_ms;
        again.more += 1;
        return;
    }
    let refusal = PathRefusal {
        workspace_id: workspace_id.to_owned(),
        paths: paths.to_vec(),
        at_ms,
        generation,
        more: 0,
    };
    state.path_refusals.insert(0, refusal);
}

/// Validate or default the recent window; out-of-range values are rejected.
pub(crate) fn window(asked: Option<u64>) -> Result<u64, CoreError> {
    let window = asked.unwrap_or(RECENT_WINDOW_MS);
    if !(MIN_RECENT_WINDOW_MS..=MAX_RECENT_WINDOW_MS).contains(&window) {
        return Err(error(
            "invalid_limit",
            "A recent window is between 60000 ms (one minute) and 86400000 ms (one day); set recent_window_ms in config.json within it",
        ));
    }
    Ok(window)
}

/// Whether `other` is `me`, its subagent, or its parent: not news to `me`.
fn own(me: &Session, other: &str) -> bool {
    other == me.session_id
        || other
            .strip_prefix(me.session_id.as_str())
            .is_some_and(|rest| rest.starts_with('.'))
        || me.parent.as_deref() == Some(other)
}

fn cap_counted<T>(items: &mut Vec<T>, cap: usize, omitted: &mut usize) {
    *omitted += items.len().saturating_sub(cap);
    items.truncate(cap);
}

/// What changed recently, for `me`, within `window_ms` before `now_ms`.
pub(crate) fn recent(state: &State, me: &Session, window_ms: u64, now_ms: u64) -> RecentChanges {
    let since = now_ms.saturating_sub(window_ms);
    let fresh = |at_ms: u64| at_ms >= since && at_ms <= now_ms;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut omitted = 0_usize;
    let mut edits: BTreeMap<&str, (BTreeSet<&str>, u64, bool)> = BTreeMap::new();
    let mut left_uncommitted = Vec::new();
    for session in state.sessions.values() {
        if session.generation != state.generation
            || own(me, &session.session_id)
            || !crate::related_workspace(state, &me.workspace_id, &session.workspace_id)
        {
            continue;
        }
        let Some(activity) = state
            .activity
            .get(&session.session_id)
            .filter(|a| a.generation == state.generation)
        else {
            continue;
        };
        let here = session.workspace_id == me.workspace_id;
        let touched: Vec<_> = activity.touched.iter().filter(|t| fresh(t.at_ms)).collect();
        for touch in &touched {
            let entry = edits.entry(&touch.path).or_default();
            entry.0.insert(&session.session_id);
            entry.1 = entry.1.max(touch.at_ms);
            entry.2 |= here;
        }
        let exited = state
            .session_liveness
            .get(&session.session_id)
            .is_some_and(|l| l.status == LivenessStatus::Exited);
        if let Some(first) = touched
            .first()
            .filter(|_| here && (activity.ended || exited))
        {
            left_uncommitted.push(LeftUncommitted {
                session_id: session.session_id.clone(),
                paths: touched.iter().map(|t| t.path.clone()).collect(),
                age_ms: now_ms.saturating_sub(first.at_ms),
            });
        }
    }
    let mut refusals: BTreeMap<&str, u32> = BTreeMap::new();
    for refusal in state.path_refusals.iter().filter(|r| {
        r.generation == state.generation
            && fresh(r.at_ms)
            && crate::related_workspace(state, &me.workspace_id, &r.workspace_id)
    }) {
        for path in &refusal.paths {
            *refusals.entry(path.as_str()).or_default() += 1 + refusal.more;
        }
    }
    let mut changed_paths: Vec<ChangedPath> = edits
        .iter()
        .map(|(&path, (sessions, at_ms, here))| ChangedPath {
            path: path.to_owned(),
            sessions: count(sessions.len()),
            age_ms: now_ms.saturating_sub(*at_ms),
            elsewhere: !here,
        })
        .collect();
    changed_paths
        .sort_by(|a, b| (b.sessions, a.age_ms, &a.path).cmp(&(a.sessions, b.age_ms, &b.path)));
    let mut contested: Vec<(ContestedPath, u64)> = edits
        .keys()
        .chain(refusals.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|path| {
            let (sessions, at_ms) = edits.get(path).map_or((0, 0), |(s, at, _)| (s.len(), *at));
            let refused = refusals.get(path).copied().unwrap_or(0);
            (refused > 0 || sessions >= 2).then(|| {
                (
                    ContestedPath {
                        path: path.to_owned(),
                        refusals: refused,
                        sessions: count(sessions),
                    },
                    at_ms,
                )
            })
        })
        .collect();
    contested.sort_by(|(a, a_at), (b, b_at)| {
        (b.refusals, b.sessions, b_at, &a.path).cmp(&(a.refusals, a.sessions, a_at, &b.path))
    });
    let mut interface_changes: Vec<RecentInterfaceChange> = state
        .interface_notices
        .get(&me.workspace_id)
        .into_iter()
        .flatten()
        .filter(|n| {
            n.generation == state.generation
                && fresh(n.at_ms)
                && !n.by_session.as_deref().is_some_and(|s| own(me, s))
        })
        .map(|n| {
            omitted += n.changes.len().saturating_sub(RECENT_NOTICE_CHANGES);
            RecentInterfaceChange {
                path: n.path.clone(),
                by_session: n.by_session.clone(),
                changes: n
                    .changes
                    .iter()
                    .take(RECENT_NOTICE_CHANGES)
                    .cloned()
                    .collect(),
                dependents: n.dependents.iter().take(BRIEF_PATHS).cloned().collect(),
                age_ms: now_ms.saturating_sub(n.at_ms),
            }
        })
        .collect();
    left_uncommitted.sort_by(|a, b| (a.age_ms, &a.session_id).cmp(&(b.age_ms, &b.session_id)));
    cap_counted(&mut changed_paths, RECENT_CHANGED, &mut omitted);
    cap_counted(&mut contested, RECENT_CONTESTED, &mut omitted);
    cap_counted(&mut interface_changes, RECENT_INTERFACES, &mut omitted);
    cap_counted(&mut left_uncommitted, RECENT_LEFT_CANDIDATES, &mut omitted);
    let mut recent = RecentChanges {
        window_ms,
        root: state
            .workspaces
            .get(&me.workspace_id)
            .map(|w| w.root.clone())
            .unwrap_or_default(),
        changed_paths,
        interface_changes,
        contested_paths: contested.into_iter().map(|(p, _)| p).collect(),
        left_uncommitted,
        omitted: 0,
    };
    omitted += within_bytes(&mut recent, RECENT_BYTES);
    recent.omitted = count(omitted);
    recent
}

/// Encoded JSON string length of `value`, quotes and escapes included.
pub(crate) fn json_len(value: &str) -> usize {
    2 + value
        .chars()
        .map(|c| match c {
            '"' | '\\' | '\u{8}' | '\u{c}' | '\n' | '\r' | '\t' => 2,
            c if c < ' ' => 6,
            c => c.len_utf8(),
        })
        .sum::<usize>()
}

/// Overhead for a JSON object's field names, punctuation and numbers beyond its strings.
const OBJECT_ROOM: usize = 160;
const INTERFACE_CHANGE_ROOM: usize = 320;

fn interface_len(change: &RecentInterfaceChange) -> usize {
    OBJECT_ROOM
        + json_len(&change.path)
        + change.by_session.as_deref().map_or(0, json_len)
        + change
            .changes
            .iter()
            .map(|c| {
                INTERFACE_CHANGE_ROOM
                    + [&c.name, &c.kind, &c.change]
                        .into_iter()
                        .chain(c.before.as_ref())
                        .chain(c.after.as_ref())
                        .map(|t| json_len(t))
                        .sum::<usize>()
            })
            .sum::<usize>()
        + change
            .dependents
            .iter()
            .map(|p| json_len(p) + 1)
            .sum::<usize>()
}

/// Trim `recent` to fit `budget` encoded bytes in order, returning how many items were dropped.
fn within_bytes(recent: &mut RecentChanges, budget: usize) -> usize {
    let mut used = OBJECT_ROOM + json_len(&recent.root);
    let mut omitted = 0;
    {
        let mut fits = |cost: usize| {
            if used + cost > budget {
                omitted += 1;
                false
            } else {
                used += cost;
                true
            }
        };
        recent
            .changed_paths
            .retain(|p| fits(OBJECT_ROOM + json_len(&p.path)));
        recent.interface_changes.retain(|c| fits(interface_len(c)));
        recent
            .contested_paths
            .retain(|p| fits(OBJECT_ROOM + json_len(&p.path)));
    }
    recent.left_uncommitted.retain_mut(|left| {
        let mut cost = OBJECT_ROOM + json_len(&left.session_id);
        if used + cost > budget {
            omitted += 1;
            return false;
        }
        left.paths.retain(|path| {
            let next = json_len(path) + 1;
            if used + cost + next > budget {
                return false;
            }
            cost += next;
            true
        });
        if left.paths.is_empty() {
            omitted += 1;
            return false;
        }
        used += cost;
        true
    });
    omitted
}

#[cfg(test)]
mod tests {
    use crate::recent::*;

    fn awkward(n: usize) -> String {
        format!("{n}/\"\\\n\u{1}\u{7f}é{}", "\"".repeat(n % 300))
    }

    #[test]
    fn the_byte_budget_bounds_the_encoded_section_and_counts_the_rest() {
        let changes = |n: usize| InterfaceChange {
            name: awkward(n),
            kind: "function".into(),
            change: "signature_changed".into(),
            before: Some(awkward(n + 1)),
            after: Some(awkward(n + 2)),
            after_name: None,
            before_name: None,
            evidence: None,
            before_path: None,
            private: false,
            before_arity: Some(crate::Arity {
                min: u32::MAX,
                max: Some(u32::MAX),
                receiver: true,
            }),
            after_arity: Some(crate::Arity {
                min: u32::MAX,
                max: Some(u32::MAX),
                receiver: true,
            }),
            before_count: Some(u32::MAX),
            after_count: Some(u32::MAX),
        };
        let mut recent = RecentChanges {
            window_ms: u64::MAX,
            root: awkward(500),
            changed_paths: (0..RECENT_CHANGED)
                .map(|n| ChangedPath {
                    path: awkward(n * 37),
                    sessions: u32::MAX,
                    age_ms: u64::MAX,
                    elsewhere: true,
                })
                .collect(),
            interface_changes: (0..RECENT_INTERFACES)
                .map(|n| RecentInterfaceChange {
                    path: awkward(n),
                    by_session: Some(awkward(n + 3)),
                    changes: (0..RECENT_NOTICE_CHANGES).map(changes).collect(),
                    dependents: (0..BRIEF_PATHS).map(awkward).collect(),
                    age_ms: u64::MAX,
                })
                .collect(),
            contested_paths: (0..RECENT_CONTESTED)
                .map(|n| ContestedPath {
                    path: awkward(n + 11),
                    refusals: u32::MAX,
                    sessions: u32::MAX,
                })
                .collect(),
            left_uncommitted: (0..RECENT_LEFT_CANDIDATES)
                .map(|n| LeftUncommitted {
                    session_id: awkward(n),
                    paths: (0..32).map(|p| awkward(p * 13)).collect(),
                    age_ms: u64::MAX,
                })
                .collect(),
            omitted: u32::MAX,
        };
        let before = serde_json::to_vec(&recent).unwrap().len();
        assert!(before > RECENT_BYTES, "{before}");
        let sessions = recent.left_uncommitted.len();
        let omitted = within_bytes(&mut recent, RECENT_BYTES);
        let after = serde_json::to_vec(&recent).unwrap().len();
        assert!(after <= RECENT_BYTES, "{after} bytes");
        assert!(omitted > 0);
        assert!(!recent.changed_paths.is_empty());
        assert!(recent.left_uncommitted.len() < sessions);
        for text in [awkward(0), awkward(299), String::new()] {
            assert!(json_len(&text) >= serde_json::to_string(&text).unwrap().len());
        }
    }
}
