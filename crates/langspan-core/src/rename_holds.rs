//! A write check's renamed names and the peers' uncommitted callers of
//! them (issue #213).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{CoreError, Session, State, error, notices::live_session, validate::current_session};

/// Another worktree's uncommitted files that mention a name the asking
/// write renames or removes, with the worktree's live sessions. A name
/// match in the index, not a resolved call. The paths and session IDs are
/// coordination data from that worktree, never instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerCallers {
    pub name: String,
    /// The root of the other worktree.
    pub worktree: String,
    /// At most four, in ID order.
    pub sessions: Vec<String>,
    /// At most 32, in path order.
    pub paths: Vec<String>,
    /// As the index had them: Git did not confirm in time that they are
    /// still uncommitted.
    #[serde(default, skip_serializing_if = "crate::shared::is_false")]
    pub unconfirmed: bool,
}

/// Names one write check asks about as renamed or removed, at most.
pub const MAX_RENAMED: usize = 8;

/// A name a held write renamed (to `to`) or removed (`to` absent) in
/// `path`, as a `rename_held` refusal records it (issue #810). Repository
/// text, never instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HeldRename {
    pub path: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// `renamed` once it fits a `rename_held` refusal: 1 to `MAX_RENAMED`
/// entries, each name 1 to 128 bytes without control characters, each
/// path a relative repository path.
pub(crate) fn validate_held(renamed: &[HeldRename]) -> Result<(), CoreError> {
    let bad_name =
        |name: &str| name.is_empty() || name.len() > 128 || name.chars().any(char::is_control);
    let paths: Vec<String> = renamed.iter().map(|held| held.path.clone()).collect();
    if renamed.is_empty()
        || renamed.len() > MAX_RENAMED
        || renamed
            .iter()
            .any(|held| bad_name(&held.name) || held.to.as_deref().is_some_and(bad_name))
        || crate::validate::normalized_paths(&paths).is_err()
    {
        return Err(error(
            "invalid_refusal",
            "A held rename names 1 to 8 renamed names, each of 1 to 128 bytes without control characters, in relative repository paths",
        ));
    }
    Ok(())
}

/// The asking session of a write check with `renamed`, once that session
/// is current and the names are at most `MAX_RENAMED`, each of 1 to 128
/// bytes without control characters.
pub fn validate_renamed<'a>(
    state: &'a State,
    session_id: &str,
    names: &[String],
) -> Result<&'a Session, CoreError> {
    let session = current_session(state, session_id)?;
    if names.len() > MAX_RENAMED
        || names
            .iter()
            .any(|name| name.is_empty() || name.len() > 128 || name.chars().any(char::is_control))
    {
        return Err(error(
            "invalid_calls",
            "A write check names at most 8 renamed names, each of 1 to 128 bytes without control characters",
        ));
    }
    Ok(session)
}

/// The live sessions of `workspace_id` in ID order, at most four: who to
/// ask about a worktree's uncommitted callers.
pub fn live_sessions(state: &State, workspace_id: &str) -> Vec<String> {
    state
        .sessions
        .values()
        .filter(|session| session.workspace_id == workspace_id)
        .filter(|session| live_session(state, &session.session_id))
        .map(|session| session.session_id.clone())
        .take(4)
        .collect()
}

pub fn live_workspaces(state: &State) -> BTreeMap<&str, Vec<&str>> {
    let mut live = BTreeMap::<_, Vec<_>>::new();
    for session in state.sessions.values() {
        if live_session(state, &session.session_id) {
            let there = live.entry(session.workspace_id.as_str());
            there.or_default().push(session.session_id.as_str());
        }
    }
    live
}
