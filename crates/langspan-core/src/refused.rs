//! Checkouts whose hooks the coordinator turns away (issue #714). A hook
//! registers its workspace before anything else it sends; when that ID is
//! bound to another root, the registration is refused with
//! `workspace_conflict` and the session is never registered, so nothing it
//! does reaches status, briefings or the dashboard. The agent keeps working
//! uncoordinated while the dashboard shows an idle machine.
//!
//! The daemon notes each such refusal here and the dashboard shows the
//! recent ones, with the registered root, so the person can rebind the ID
//! (`workspace move`) or give the checkout one of its own. The record is the
//! daemon's own memory, not an event: a refusal changes no state, and a hook
//! that runs on every tool call would otherwise write an event per call.

use serde::{Deserialize, Serialize};

use crate::{
    BRIEF_HORIZON_MS, State,
    dashboard::{clip, encoded},
};

/// Refused (workspace, root) pairs remembered, at most. A new pair beyond
/// it replaces the one refused longest ago.
pub const MAX_REFUSED: usize = 4;

/// Encoded bytes the rows may take in a dashboard view, as each of its
/// other sections do. A row's paths are clipped, so one always fits.
const REFUSED_BYTES: usize = 4 * 1024;

/// One checkout whose registration under `workspace_id` was refused within
/// the briefing horizon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefusedRow {
    pub workspace_id: String,
    /// The root the refused registration named.
    pub root: String,
    /// The root the ID is registered at.
    pub registered_root: String,
    /// Refusals of this pair since the daemon started.
    pub refusals: u32,
    pub age_ms: u64,
}

/// The refusals one daemon run has seen, by workspace ID and root.
#[derive(Debug, Default)]
pub struct Refusals {
    seen: Vec<Refused>,
}

#[derive(Debug)]
struct Refused {
    workspace_id: String,
    root: String,
    refusals: u32,
    at_ms: u64,
}

impl Refusals {
    /// Notes that registering `workspace_id` at `root` was refused at
    /// `now_ms`.
    pub fn record(&mut self, workspace_id: String, root: String, now_ms: u64) {
        let known = self
            .seen
            .iter_mut()
            .find(|seen| seen.workspace_id == workspace_id && seen.root == root);
        if let Some(seen) = known {
            seen.refusals = seen.refusals.saturating_add(1);
            seen.at_ms = now_ms;
            return;
        }
        if self.seen.len() >= MAX_REFUSED
            && let Some(oldest) = self
                .seen
                .iter()
                .enumerate()
                .min_by_key(|(_, seen)| seen.at_ms)
                .map(|(index, _)| index)
        {
            self.seen.swap_remove(oldest);
        }
        self.seen.push(Refused {
            workspace_id,
            root,
            refusals: 1,
            at_ms: now_ms,
        });
    }

    /// The refusals within the briefing horizon whose ID is still bound to
    /// another root, newest first, within `REFUSED_BYTES`. One the person
    /// resolved (the ID moved to that root, or was removed) is left out.
    pub fn rows(&self, state: &State, now_ms: u64) -> Vec<RefusedRow> {
        let mut rows: Vec<RefusedRow> = self
            .seen
            .iter()
            .filter_map(|seen| {
                let registered = state.workspaces.get(&seen.workspace_id)?;
                let age_ms = now_ms.saturating_sub(seen.at_ms);
                (registered.root != seen.root && age_ms <= BRIEF_HORIZON_MS).then(|| RefusedRow {
                    workspace_id: seen.workspace_id.clone(),
                    root: clip(&seen.root),
                    registered_root: clip(&registered.root),
                    refusals: seen.refusals,
                    age_ms,
                })
            })
            .collect();
        rows.sort_by_key(|row| row.age_ms);
        let mut bytes = 0;
        rows.retain(|row| {
            bytes += 100
                + encoded(&row.workspace_id)
                + encoded(&row.root)
                + encoded(&row.registered_root);
            bytes <= REFUSED_BYTES
        });
        rows
    }
}
