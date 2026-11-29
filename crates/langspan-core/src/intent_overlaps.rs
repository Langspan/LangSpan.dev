//! What a new intent overlaps (issue #715, ADR 0047): the live work of other
//! sessions that shares a path with the paths a session has just declared,
//! in the same repository across its linked worktrees (the scope briefings
//! and `reserve` use). Advisory: the intent is recorded whatever it overlaps.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::sessions::finished;
use crate::shared::live_lease;
use crate::{BRIEF_HORIZON_MS, Session, State};

/// Entries an answer lists; the rest are counted.
pub const MAX_INTENT_OVERLAPS: usize = 8;

/// What kind of live work shares a path with the new intent.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum OverlapKind {
    Intent,
    Admission,
    PromptTarget,
}

/// One other session's live work that shares paths with a new intent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntentOverlap {
    pub session_id: String,
    pub kind: OverlapKind,
    /// The paths both name, sorted.
    pub paths: Vec<String>,
    /// The other session's checkout root, when it is not the caller's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// The overlaps of a new intent: newest first, at most `MAX_INTENT_OVERLAPS`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntentOverlaps {
    pub entries: Vec<IntentOverlap>,
    /// Entries past the limit.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u32,
    /// True when LangSpan has not scanned the caller's checkout yet: only
    /// this checkout's work is listed, not that of its other worktrees.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worktrees_unavailable: bool,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl IntentOverlaps {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && !self.worktrees_unavailable
    }
}

/// Other running sessions' work sharing a path with `paths`, as session
/// `me` declares them. Newest first by the other session's last activity.
pub(crate) fn intent_overlaps(
    state: &State,
    me: &Session,
    paths: &[String],
    now_ms: u64,
) -> IntentOverlaps {
    let mine: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let repository = state
        .workspace_git
        .get(&me.workspace_id)
        .map(|git| git.repository_id.as_str());
    let scope_unknown = repository.is_none() && !state.scan_failures.contains_key(&me.workspace_id);
    let shared = |theirs: &[String]| -> Vec<String> {
        theirs
            .iter()
            .filter(|path| mine.contains(path.as_str()))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let mut found: Vec<(u64, IntentOverlap)> = Vec::new();
    for peer in state.sessions.values() {
        // A subagent's parent knows its own work, as in a briefing.
        if peer.session_id == me.session_id
            || peer.generation != state.generation
            || me.parent.as_deref() == Some(peer.session_id.as_str())
            || finished(state, &peer.session_id)
        {
            continue;
        }
        let same_workspace = peer.workspace_id == me.workspace_id;
        let same_repository = repository.is_some()
            && state
                .workspace_git
                .get(&peer.workspace_id)
                .map(|git| git.repository_id.as_str())
                == repository;
        if !same_workspace && !same_repository {
            continue;
        }
        let worktree = if same_workspace {
            None
        } else {
            state
                .workspaces
                .get(&peer.workspace_id)
                .map(|workspace| workspace.root.clone())
        };
        let activity = state
            .activity
            .get(&peer.session_id)
            .filter(|activity| activity.generation == state.generation);
        let seen = activity.map_or(0, |activity| activity.last_seen_ms());
        let mut add = |kind: OverlapKind, theirs: &[String]| {
            let paths = shared(theirs);
            if !paths.is_empty() {
                found.push((
                    seen,
                    IntentOverlap {
                        session_id: peer.session_id.clone(),
                        kind,
                        paths,
                        worktree: worktree.clone(),
                    },
                ));
            }
        };
        if let Some(intent) = state
            .intents
            .get(&peer.session_id)
            .filter(|intent| intent.generation == state.generation)
        {
            add(OverlapKind::Intent, &intent.paths);
        }
        let held: Vec<String> = state
            .leases
            .values()
            .filter(|lease| lease.session_id == peer.session_id && live_lease(state, lease, now_ms))
            .flat_map(|lease| lease.paths.iter().cloned())
            .collect();
        add(OverlapKind::Admission, &held);
        if let Some(targets) = activity
            .and_then(|activity| activity.prompt_targets.as_ref())
            .filter(|targets| now_ms.saturating_sub(targets.at_ms) <= BRIEF_HORIZON_MS)
        {
            add(OverlapKind::PromptTarget, &targets.paths);
        }
    }
    found.sort_by(|(a_seen, a), (b_seen, b)| {
        b_seen
            .cmp(a_seen)
            .then_with(|| a.session_id.cmp(&b.session_id))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    let omitted = found.len().saturating_sub(MAX_INTENT_OVERLAPS);
    IntentOverlaps {
        entries: found
            .into_iter()
            .take(MAX_INTENT_OVERLAPS)
            .map(|(_, entry)| entry)
            .collect(),
        omitted: u32::try_from(omitted).unwrap_or(u32::MAX),
        worktrees_unavailable: scope_unknown,
    }
}
