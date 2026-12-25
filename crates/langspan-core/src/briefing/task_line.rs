//! A peer's task line: told once, for as long as the peer runs.

use std::borrow::Borrow;
use std::collections::BTreeSet;

use crate::{LivenessStatus, PeerWork, State};

/// A peer's task line: its declared intent, or else the line taken from its
/// prompt.
fn task<'a>(intent: Option<&'a str>, summary: Option<&'a str>) -> Option<&'a str> {
    intent
        .filter(|task| !task.is_empty())
        .or(summary)
        .filter(|task| !task.is_empty())
}

pub(crate) fn current_task<'a>(
    state: &'a State,
    id: &str,
    summary: Option<&'a str>,
    now_ms: u64,
) -> Option<&'a str> {
    task(
        state
            .intents
            .get(id)
            .filter(|i| i.unexpired(now_ms))
            .map(|intent| intent.summary.as_str()),
        summary,
    )
}

fn peer_task_key(session: &(impl Borrow<str> + ?Sized), line: &str) -> u64 {
    super::peer_item_key(session, "task", line)
}

/// The key of `peer`'s task line, apart from the peer's own line (issue
/// #880), so a change in whether the peer runs is told without its task.
pub(super) fn task_key(peer: &PeerWork) -> Option<u64> {
    let line = task(peer.intent.as_deref(), peer.summary.as_deref());
    line.map(|line| peer_task_key(&peer.session_id, line))
}

/// `keys`, with each task-line key in `told` of a peer still running. Told
/// once per peer, it outlasts a briefing that leaves the peer out and goes
/// when the peer ends; a changed task has a key of its own.
pub(super) fn keep_told(
    state: &State,
    now_ms: u64,
    session_id: &str,
    told: &BTreeSet<u64>,
    mut keys: Vec<u64>,
) -> Vec<u64> {
    for peer in state.sessions.values() {
        let id = peer.session_id.as_str();
        let activity = state.activity.get(id);
        let ended = activity.is_some_and(|activity| activity.ended)
            || state
                .session_liveness
                .get(id)
                .is_some_and(|liveness| liveness.status == LivenessStatus::Exited);
        if id == session_id || peer.generation != state.generation || ended {
            continue;
        }
        let summary = activity.and_then(|a| a.summary.as_deref());
        let line = current_task(state, id, summary, now_ms);
        let line = line.map(|line| peer_task_key(&peer.session_id, line));
        keys.extend(line.filter(|key| told.contains(key) && !keys.contains(key)));
    }
    keys
}

#[cfg(test)]
mod tests {
    use crate::briefing::task_line::{peer_task_key, task_key};
    use crate::briefing::{PeerWork, peer_path_key};

    #[test]
    fn peer_task_key_matches_peer_path_key_and_task_key() {
        let peer = PeerWork {
            session_id: "bob".into(),
            workspace_id: "w1".into(),
            workspace_root: "/repo".into(),
            same_workspace: true,
            branch_ref: None,
            liveness: None,
            ended: false,
            summary: Some("Fix parser".into()),
            intent: None,
            editing: Vec::new(),
            recent: Vec::new(),
            overlap: Vec::new(),
            target_overlap: Vec::new(),
            more_shared: 0,
            relation: None,
            place_told: false,
        };
        assert_eq!(task_key(&peer), Some(peer_task_key("bob", "Fix parser")));
        assert_eq!(
            peer_task_key("bob", "Fix parser"),
            peer_path_key(&peer, "task", "Fix parser"),
        );
    }
}
