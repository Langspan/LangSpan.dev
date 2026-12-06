pub use super::BRIEFING_LIMIT;
pub(crate) use super::output::try_lock as try_lock_output;
pub(crate) use super::preview::fits_whole;
#[cfg(test)]
pub(crate) use super::preview::shows_all_inflight;
#[cfg(test)]
pub(crate) use super::recent::HEADING as RECENT_HEADING;
pub(crate) use super::recent::confirm_left;
pub use super::render::{
    BRIEFING, UNCOORDINATED, compose_context, render_briefing, render_code_briefing,
    render_swarm_brief,
};
#[cfg(test)]
pub(crate) use super::render::{
    CHECK_RESULT, CHECKS_LIMIT, CODE_SHARE, CODE_SKIPPED, COMPARISON_LIMIT, INFLIGHT_PARTIAL,
    MORE_FAILURES, PEER_LINE_LIMIT, PEERS_MINIMUM, PEERS_NOT_SHOWN, definitions_text,
    has_peer_content, inflight_line, interface_change_text, render_checks, render_comparison,
    render_peers_placed,
};
pub(crate) use super::render::{
    CONFLICT, STALE_SOURCE, SWARM_BRIEF_ROOM, UNREAD_LINES, compose_context_placed, has_content,
    interface_impact_line, name_line, render_briefing_placed, reply_context_bytes, session_label,
    shown_notice_ids, unplaced_keys,
};
use super::since;
pub(crate) use super::since::away_after_ms;
pub(crate) use super::trail::facts as trail_facts;

pub(crate) fn away_section(
    since: &langspan_core::Since,
    workspace_id: &str,
    room: usize,
    note: &mut String,
) -> Option<String> {
    if !since.ongoing {
        return None;
    }
    let section = since::section(since, workspace_id, room.saturating_sub(2));
    if section.is_none() && since::section(since, workspace_id, since::SECTION_BYTES).is_some() {
        note.push_str(&format!(
            "; since-away section deferred: no room left in this reply; {}",
            since::full_command(workspace_id)
        ));
    }
    section
}
