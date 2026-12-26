use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{CoreError, Session, State, error, notices::live_session, validate::current_session};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerCallers {
    pub name: String,
    pub worktree: String,
    pub sessions: Vec<String>,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "crate::shared::is_false")]
    pub unconfirmed: bool,
}

pub const MAX_RENAMED: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HeldRename {
    pub path: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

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
