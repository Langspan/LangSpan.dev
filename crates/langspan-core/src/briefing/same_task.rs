//! Same task (issue #537): whether two sessions' recorded work shows one
//! task. Decided from prompt targets and held files alone, never from model
//! judgment, so both sessions reach the same answer.

use std::collections::BTreeSet;

use crate::{LivenessStatus, PeerWork, State};

/// That peer `session_id` is on the asking session's task: told once per
/// peer.
pub(super) fn key(session_id: &str) -> u64 {
    super::item_key(&["peer", session_id, "same_task"])
}

/// A peer's task line: its declared intent, or else the line taken from its
/// prompt.
fn task<'a>(intent: Option<&'a str>, summary: Option<&'a str>) -> Option<&'a str> {
    intent
        .filter(|task| !task.is_empty())
        .or(summary)
        .filter(|task| !task.is_empty())
}

/// The key of `peer`'s task line, apart from the peer's own line (issue
/// #880), so a change in whether the peer runs is told without its task.
pub(super) fn task_key(peer: &PeerWork) -> Option<u64> {
    let line = task(peer.intent.as_deref(), peer.summary.as_deref());
    line.map(|line| super::peer_path_key(peer, "task", line))
}

/// `keys`, with each same-task and task-line key in `told` of a peer still
/// running. Told once per peer, they outlast a briefing that leaves the peer
/// out (a hold expired, a prompt pointed elsewhere, its edits aged) and go
/// when the peer ends; a changed task has a key of its own.
pub(super) fn keep_told(
    state: &State,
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
        let line = task(
            state.intents.get(id).map(|intent| intent.summary.as_str()),
            activity.and_then(|activity| activity.summary.as_deref()),
        );
        // `peer_path_key`'s key for the line.
        let line = line.map(|line| super::item_key(&["peer", id, "task", line]));
        for key in [key(id)].into_iter().chain(line) {
            if told.contains(&key) && !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// One session's side: where its last recent prompt points (its prompt
/// targets), and the files it holds (its claims).
pub(super) type Work<'a> = (&'a BTreeSet<String>, &'a BTreeSet<String>);

/// Whether `a` and `b` are on the same task: a file one's prompt points at
/// is one the other's prompt points at or holds. Symmetric. Files both only
/// hold or edit are an overlap, not the same task.
pub(super) fn same_task((a_targets, a_claims): Work, (b_targets, b_claims): Work) -> bool {
    !a_targets.is_disjoint(b_targets)
        || !a_targets.is_disjoint(b_claims)
        || !b_targets.is_disjoint(a_claims)
}

#[cfg(test)]
mod tests {
    use crate::briefing::same_task::same_task;
    use std::collections::BTreeSet;

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn targets_meeting_targets_or_claims_match_both_ways_and_nothing_else_does() {
        let (http, footer, none) = (set(&["src/http.rs"]), set(&["src/footer.rs"]), set(&[]));
        let cases = [
            ((&http, &none), (&http, &none), true),
            ((&http, &none), (&none, &http), true),
            ((&http, &footer), (&footer, &none), true),
            // Disjoint targets, and claims alone, never match.
            ((&http, &none), (&footer, &none), false),
            ((&none, &http), (&none, &http), false),
            ((&none, &none), (&none, &none), false),
        ];
        for (a, b, expected) in cases {
            assert_eq!(same_task(a, b), expected, "{a:?} {b:?}");
            assert_eq!(same_task(b, a), expected, "not symmetric: {a:?} {b:?}");
        }
    }
}
