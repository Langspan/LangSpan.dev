use crate::text::clean;

const HOLDS: &str = "A file another session is editing in this checkout is held until that edit finishes. Work in another worktree or on another machine is never held; shared files there can conflict when the branches integrate. Re-read a listed file before changing it.";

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
