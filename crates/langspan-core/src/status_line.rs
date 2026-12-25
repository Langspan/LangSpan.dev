//! For the person's status line (roadmap H2): how many writes LangSpan
//! refused today, and which workspace holds a directory.
//!
//! Refusals are `WriteRefused` events. Their times are on the daemon's
//! monotonic clock, so each daemon start records a `ClockAnchored` event
//! pairing that clock with the wall clock; a refusal is placed on a day by its
//! generation's anchor as it is applied. A refusal of a generation that has no
//! anchor (history written by a build before it) is never counted.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{State, Workspace};

/// Refusals are counted per quarter of an hour: every day anywhere starts on one.
pub(crate) const REFUSAL_QUARTER_MS: u64 = 15 * 60 * 1000;
/// Refusals older than this, before the newest one, are dropped: no day is
/// longer.
pub(crate) const REFUSAL_RETENTION_MS: u64 = 48 * 60 * 60 * 1000;
/// Paths one `WriteRefused` event keeps.
pub const REFUSAL_PATHS: usize = 8;

/// The daemon's monotonic clock read together with the wall clock when a
/// generation started.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClockAnchor {
    pub generation: u64,
    /// The daemon's clock (`now_ms` as the core is told it).
    pub clock_ms: u64,
    /// Milliseconds since the Unix epoch.
    pub wall_ms: u64,
}

impl ClockAnchor {
    /// Where a time on this generation's clock falls in wall time.
    pub fn wall(&self, clock_ms: u64) -> u64 {
        if clock_ms >= self.clock_ms {
            self.wall_ms.saturating_add(clock_ms - self.clock_ms)
        } else {
            self.wall_ms.saturating_sub(self.clock_ms - clock_ms)
        }
    }
}

/// Why a write was refused: the kind a `WriteRefused` event records.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// Another session holds one of the paths (`denied`).
    Conflict,
    /// A file changed after this session last read it (`denied_stale`).
    StaleBase,
    /// The edit would change lines another session wrote, unread
    /// (`denied_unread`).
    UnreadLines,
    /// A commit would take another live session's changes
    /// (`denied_commit`). Decided by the hook and reported to the daemon.
    CommitHeld,
    /// A write held once because it renames or removes a name another
    /// worktree's uncommitted files still use (issues #213, #810). Decided
    /// by the hook and reported to the daemon with the names (`renamed`).
    RenameHeld,
}

impl RefusalKind {
    /// A refusal decided outside the coordinator and reported to it: of a
    /// commit or a rename held once, so no later admission
    /// settles it.
    pub(crate) fn reported(&self) -> bool {
        matches!(self, Self::CommitHeld | Self::RenameHeld)
    }
}

/// A refusal placed in wall time, for the status line's count. Never in a
/// status reply; serialized only into a retention snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecentRefusal {
    pub workspace_id: String,
    pub wall_ms: u64,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub more: u32,
}

/// Record a refusal when its generation is anchored: newest first, those
/// older than `REFUSAL_RETENTION_MS` before it dropped.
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

/// The registered workspace holding `root`: the one with the longest root
/// that is `root` or one of its ancestors.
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

/// The workspaces of the same repository as `workspace_id` (its linked
/// worktrees), or only itself when its repository is not known.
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

/// The refusals at or after `from_ms` (wall clock) of the workspaces `ours`
/// names.
pub(crate) fn refusals_since(state: &State, from_ms: u64, ours: impl Fn(&str) -> bool) -> u32 {
    state
        .refusals
        .iter()
        .filter(|refusal| refusal.wall_ms >= from_ms && ours(&refusal.workspace_id))
        .map(|refusal| 1 + refusal.more)
        .sum()
}
