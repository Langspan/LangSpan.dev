use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{State, Workspace};

pub(crate) const REFUSAL_QUARTER_MS: u64 = 15 * 60 * 1000;
pub(crate) const REFUSAL_RETENTION_MS: u64 = 48 * 60 * 60 * 1000;
pub const REFUSAL_PATHS: usize = 8;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClockAnchor {
    pub generation: u64,
    pub clock_ms: u64,
    pub wall_ms: u64,
}

impl ClockAnchor {
    pub fn wall(&self, clock_ms: u64) -> u64 {
        if clock_ms >= self.clock_ms {
            self.wall_ms.saturating_add(clock_ms - self.clock_ms)
        } else {
            self.wall_ms.saturating_sub(self.clock_ms - clock_ms)
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    Conflict,
    StaleBase,
    UnreadLines,
    CommitHeld,
    RenameHeld,
}

impl RefusalKind {
    pub(crate) fn reported(&self) -> bool {
        matches!(self, Self::CommitHeld | Self::RenameHeld)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecentRefusal {
    pub workspace_id: String,
    pub wall_ms: u64,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub more: u32,
}

pub(crate) fn remember(state: &mut State, workspace_id: &str, at_ms: u64, generation: u64) {
    let Some(anchor) = state
        .clock_anchor
        .filter(|anchor| anchor.generation == generation)
    else {
        return;
    };
    let wall_ms = anchor.wall(at_ms);
    state
        .refusals
        .retain(|kept| kept.wall_ms.saturating_add(REFUSAL_RETENTION_MS) >= wall_ms);
    let again = state.refusals.iter_mut().find(|kept| {
        kept.wall_ms / REFUSAL_QUARTER_MS == wall_ms / REFUSAL_QUARTER_MS
            && kept.workspace_id == workspace_id
    });
    if let Some(again) = again {
        again.more += 1;
        return;
    }
    let refusal = RecentRefusal {
        workspace_id: workspace_id.to_owned(),
        wall_ms,
        more: 0,
    };
    state.refusals.insert(0, refusal);
}

pub(crate) fn workspace_at<'a>(state: &'a State, root: &str) -> Option<&'a Workspace> {
    state
        .workspaces
        .values()
        .filter(|workspace| {
            let base = workspace.root.trim_end_matches('/');
            root == workspace.root
                || root
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|workspace| workspace.root.len())
}

pub(crate) fn repository_of<'a>(state: &'a State, workspace_id: &'a str) -> BTreeSet<&'a str> {
    match state.workspace_git.get(workspace_id) {
        Some(git) => state
            .workspace_git
            .iter()
            .filter(|(_, other)| other.repository_id == git.repository_id)
            .map(|(id, _)| id.as_str())
            .chain([workspace_id])
            .collect(),
        None => BTreeSet::from([workspace_id]),
    }
}

pub(crate) fn refusals_since(state: &State, from_ms: u64, ours: impl Fn(&str) -> bool) -> u32 {
    state
        .refusals
        .iter()
        .filter(|refusal| refusal.wall_ms >= from_ms && ours(&refusal.workspace_id))
        .map(|refusal| 1 + refusal.more)
        .sum()
}
