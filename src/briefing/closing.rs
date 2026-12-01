//! The last line of a peer briefing.
use crate::text::clean;

const HOLDS: &str = "A file another session is editing in this checkout is held until that edit finishes. Work in another worktree or on another machine is never held; shared files there can conflict when the branches integrate. Re-read a listed file before changing it.";

/// What a briefing ends with, and the command for the full view to add
/// after it where room is left. A briefing of changes only (issue #222)
/// comes with most turns, so it ends with neither: the hold explanation and
/// the command are said once per context, at the end of the full view that
/// comes before it (issues #674, #871), and the skill names `langspan_brief`
/// for everything a delta leaves out.
pub(crate) fn lines(briefing: &langspan_core::Briefing) -> (String, String) {
    if briefing.delta || briefing.unchanged > 0 {
        return (String::new(), String::new());
    }
    let command = format!(
        " `langspan brief {} --request-id NEW_ID` shows this view again.",
        clean(&briefing.session_id, 128)
    );
    (HOLDS.to_owned(), command)
}
