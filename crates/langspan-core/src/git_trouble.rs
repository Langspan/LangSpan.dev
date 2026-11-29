//! Git trouble seen in an agent's shell (issue #83,
//! [ADR 0019](../../../docs/adr/0019-person-facing-surfaces-and-usage-accounting.md)):
//! a hook that read a finished Git command's result records what kind of
//! trouble it was as `git_trouble_observed`. A kind and the Git verb only;
//! no command text, output or commit message reaches the core.

use serde::{Deserialize, Serialize};

use crate::{
    ClockAnchor, CoreError, Decision, Event, Outcome, SessionId, State, WorkspaceId, error,
    known_session,
};

/// How many of the newest `git_trouble_observed` events `git_trouble` reads.
pub const GIT_TROUBLE_EVENTS: usize = 100_000;

/// One workspace's Git trouble seen in agents' shells, from the event log.
/// Only a response carries it, so it ignores a field it does not know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTrouble {
    pub conflicts: u64,
    pub rejected_pushes: u64,
    pub reverts: u64,
    /// The wall time (Unix milliseconds) of the first one counted, when its
    /// coordinator's clock was anchored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    /// More than `GIT_TROUBLE_EVENTS` were recorded: older ones are not
    /// counted.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub older_unread: bool,
}

/// Count `workspace_id`'s `git_trouble_observed` events among `events`, in
/// log order; each `clock_anchored` before them places their times.
pub fn live_trouble(events: &[Event], workspace_id: &WorkspaceId) -> LiveTrouble {
    let mut anchor: Option<&ClockAnchor> = None;
    let mut live = LiveTrouble::default();
    for event in events {
        match event {
            Event::ClockAnchored { anchor: placed } => anchor = Some(placed),
            Event::GitTroubleObserved {
                workspace_id: of,
                kind,
                at_ms,
                generation,
                ..
            } if of == workspace_id.as_str() => {
                let count = match kind {
                    GitTroubleKind::Conflict => &mut live.conflicts,
                    GitTroubleKind::RejectedPush => &mut live.rejected_pushes,
                    GitTroubleKind::Revert => &mut live.reverts,
                };
                *count = count.saturating_add(1);
                if live.since_ms.is_none() {
                    live.since_ms = anchor
                        .filter(|anchor| anchor.generation == *generation)
                        .map(|anchor| anchor.wall(*at_ms));
                }
            }
            _ => {}
        }
    }
    live
}

/// What went wrong, or was undone, in one Git command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitTroubleKind {
    /// The command stopped on a conflict.
    Conflict,
    /// The remote refused the push.
    RejectedPush,
    /// A commit was reverted.
    Revert,
}

/// The Git command that met the trouble.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitVerb {
    Pull,
    Merge,
    Rebase,
    CherryPick,
    StashPop,
    Push,
    Revert,
}

impl GitTroubleKind {
    /// Its wire name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::RejectedPush => "rejected_push",
            Self::Revert => "revert",
        }
    }
}

impl GitVerb {
    /// The Git command it names, as typed.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pull => "pull",
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::StashPop => "stash pop",
            Self::Push => "push",
            Self::Revert => "revert",
        }
    }
}

/// One classified Git command result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitTrouble {
    pub kind: GitTroubleKind,
    pub verb: GitVerb,
}

impl GitTrouble {
    /// Whether this verb can meet this kind of trouble: only a push is
    /// rejected, a push never conflicts, and only `revert` reverts.
    pub(crate) fn is_possible(self) -> bool {
        match self.kind {
            GitTroubleKind::Conflict => self.verb != GitVerb::Push,
            GitTroubleKind::RejectedPush => self.verb == GitVerb::Push,
            GitTroubleKind::Revert => self.verb == GitVerb::Revert,
        }
    }
}

/// A recorded `git_trouble_observed` changes no state; its pair is checked
/// as it was when it was decided.
pub(crate) fn apply((kind, verb): (GitTroubleKind, GitVerb)) -> Result<(), CoreError> {
    if !(GitTrouble { kind, verb }).is_possible() {
        return Err(error(
            "invalid_git_trouble",
            "A rejected push is a push's, a revert is a revert's, and a push does not conflict; send the kind the command's result showed",
        ));
    }
    Ok(())
}

/// `record_git_trouble`, recorded as `git_trouble_observed`.
pub(crate) fn decide(
    state: &State,
    session_id: &SessionId,
    (kind, verb): (GitTroubleKind, GitVerb),
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let session_id = session_id.as_str();
    let session = known_session(state, session_id)?;
    apply((kind, verb))?;
    Ok(Decision {
        events: vec![Event::GitTroubleObserved {
            session_id: session_id.into(),
            workspace_id: session.workspace_id.clone(),
            kind,
            verb,
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::GitTroubleRecorded {
            session_id: session_id.into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use crate::{GitTrouble, GitTroubleKind, GitVerb};

    #[test]
    fn only_possible_pairs_are_accepted() {
        let pair = |kind, verb| GitTrouble { kind, verb }.is_possible();
        assert!(pair(GitTroubleKind::Conflict, GitVerb::Merge));
        assert!(pair(GitTroubleKind::Conflict, GitVerb::StashPop));
        assert!(pair(GitTroubleKind::Conflict, GitVerb::Revert));
        assert!(!pair(GitTroubleKind::Conflict, GitVerb::Push));
        assert!(pair(GitTroubleKind::RejectedPush, GitVerb::Push));
        assert!(!pair(GitTroubleKind::RejectedPush, GitVerb::Pull));
        assert!(pair(GitTroubleKind::Revert, GitVerb::Revert));
        assert!(!pair(GitTroubleKind::Revert, GitVerb::Merge));
    }
}
