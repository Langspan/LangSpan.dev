//! Events for the items in a delivering briefing.
use super::{PEER_LISTS, peer_paths};
use crate::*;
use std::collections::BTreeSet;

/// The most paths one delivery records as briefed.
const MAX_BRIEFED_PATHS: usize = 64;

/// The distinct paths `briefing` showed, sorted, at most `MAX_BRIEFED_PATHS`
/// (none when `shown` is false): what a peer works on, and the files this
/// session read that a peer has since edited.
pub(super) fn briefed_paths(briefing: &Briefing, shown: bool) -> Vec<String> {
    if !shown {
        return Vec::new();
    }
    let mut paths: BTreeSet<&str> = briefing
        .stale_reads
        .iter()
        .map(|s| s.path.as_str())
        .collect();
    for peer in &briefing.peers {
        for kind in PEER_LISTS {
            paths.extend(peer_paths(peer, kind));
        }
    }
    paths
        .into_iter()
        .take(MAX_BRIEFED_PATHS)
        .map(String::from)
        .collect()
}

pub(super) fn has_pending_items(briefing: &Briefing) -> bool {
    briefing
        .swarm
        .as_ref()
        .is_some_and(|s| !s.notices.is_empty())
        || !briefing.messages.is_empty()
        || !briefing.remote_messages.is_empty()
        || !briefing.uncoordinated.is_empty()
        || !briefing.retracted.is_empty()
        || !briefing.checks.is_empty()
        || !briefing.left_work.is_empty()
        || briefing.trail.is_some()
}

pub(super) fn record_items(
    events: &mut Vec<Event>,
    briefing: &Briefing,
    command: &Command,
    now_ms: u64,
    generation: u64,
) {
    let session_id = &briefing.session_id;
    events.extend(crate::messages::briefing_message_events(
        &briefing.messages,
        session_id,
        command,
        now_ms,
        generation,
    ));
    events.extend(crate::remote::delivered(briefing));
    events.extend(
        briefing
            .retracted
            .iter()
            .map(|retracted| Event::RetractionDelivered {
                session_id: session_id.clone(),
                message_id: retracted.message_id.clone(),
            }),
    );
    events.extend(briefing.trail.iter().map(|view| Event::TrailTaken {
        workspace_id: view.trail.workspace_id.clone(),
        from: view.trail.session_id.clone(),
        session_id: session_id.clone(),
    }));
    events.extend(briefing.checks.iter().map(|notice| Event::CheckDelivered {
        session_id: session_id.clone(),
        check_id: notice.check_id.clone(),
    }));
}

pub(super) fn fill_start(
    state: &State,
    briefing: &mut Briefing,
    window: u64,
    now_ms: u64,
) -> Result<(), CoreError> {
    let me = current_session(state, &briefing.session_id)?;
    briefing.recent = Some(recent::recent(state, me, window, now_ms));
    crate::ledger::fill_rejoin_tasks(state, me, briefing);
    Ok(())
}

pub(crate) fn apply_briefing_delivered(state: &mut State, event: &Event) -> Result<(), CoreError> {
    let Event::BriefingDelivered {
        session_id,
        signature,
        told,
        told_at_ms,
        paths,
    } = event
    else {
        return Ok(());
    };
    current_session(state, session_id)?;
    if signature.len() > 64 || told.len() > MAX_TOLD {
        return Err(error(
            "invalid_event",
            "A briefing signature is at most 64 bytes, and a delivery names at most 256 item keys",
        ));
    }
    if paths.len() > MAX_BRIEFED_PATHS {
        return Err(error(
            "invalid_event",
            "A delivery names at most 64 briefed paths",
        ));
    }
    let activity = activity_mut(state, session_id);
    activity.briefed = Some(signature.clone());
    activity.told = told.clone();
    if let Some(at_ms) = told_at_ms {
        activity.told_at_ms = *at_ms;
    }
    crate::swarm::confirm_notices(state, session_id, told);
    Ok(())
}
