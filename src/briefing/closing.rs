//! The last line of a peer briefing.
use crate::text::clean;

const HOLDS: &str = "A file another session is editing in this checkout is held until that edit finishes. Work in another worktree or on another machine is never held; shared files there can conflict when the branches integrate. Re-read a listed file before changing it.";

/// What a briefing ends with, and the command for the full view to add
/// after it where room is left. A briefing of changes only (issue #222)
/// counts what it left out and names `langspan_brief`; it comes with most
/// turns, so the shell command is said once per context instead, at the end
/// of the full view that comes before it (issue #674).
pub(crate) fn lines(briefing: &langspan_core::Briefing) -> (String, String) {
    if briefing.delta || briefing.unchanged > 0 {
        let count = briefing.unchanged;
        let pointer = if count > 0 {
            format!("({count} unchanged item(s) not repeated; langspan_brief shows all.)")
        } else {
            String::new()
        };
        return (pointer, String::new());
    }
    let command = format!(
        " `langspan brief {} --request-id NEW_ID` shows this view again.",
        clean(&briefing.session_id, 128)
    );
    (HOLDS.to_owned(), command)
}
