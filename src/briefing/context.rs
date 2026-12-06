use super::since;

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
