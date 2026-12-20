//! Whether `session_id` may adopt `from`'s uncommitted work (issues #161 and
//! #729): the checks an adoption passes before anything else is decided.

use crate::{CoreError, Session, SessionId, State, error, known_session};

/// The adopter's session, once `from` is another registered session of its
/// workspace that has ended, and the adopter has not; with `same_task`, also
/// one with the adopter's task line.
pub(super) fn adoptable<'a>(
    state: &'a State,
    session_id: &SessionId,
    from: &str,
    same_task: bool,
) -> Result<&'a Session, CoreError> {
    let session_id = session_id.as_str();
    let me = known_session(state, session_id)?;
    let theirs = known_session(state, from)?;
    if session_id == from {
        return Err(error(
            "invalid_adoption",
            "A session cannot adopt its own work; name the ended session whose work to take over",
        ));
    }
    if super::finished(state, session_id) {
        let exited = state
            .session_liveness
            .get(session_id)
            .is_some_and(|liveness| liveness.status == crate::LivenessStatus::Exited);
        let message = if exited {
            format!(
                "Session {session_id} has ended (its process exited); adopt from a live session, or register a new session with `langspan session start SESSION {} --request-id ID`",
                me.workspace_id
            )
        } else {
            format!(
                "Session {session_id} has ended; adopt from the session that continues the task, or register it again with `langspan session start {session_id} {} --request-id ID`",
                me.workspace_id
            )
        };
        return Err(error("session_ended", &message));
    }
    if theirs.workspace_id != me.workspace_id {
        return Err(error(
            "other_workspace",
            &format!(
                "That session worked in workspace {:?}, not this session's {:?}; only an ended session's work in the same checkout can be adopted",
                theirs.workspace_id, me.workspace_id
            ),
        ));
    }
    if !super::finished(state, from) {
        let message = match state.session_liveness.get(from) {
            Some(liveness) if liveness.status == crate::LivenessStatus::Alive => format!(
                "That session has not ended: its process {} was running when this adoption checked it. Adopt again once it exits; each adoption checks the process again",
                liveness.process.pid
            ),
            _ => "That session has not ended: LangSpan has neither its end nor a process to watch for it. Ask it to commit its own work, or adopt once its host reports the end (`langspan session attach-pid SESSION PID` binds a process to watch)".to_owned(),
        };
        return Err(error("session_live", &message));
    }
    if same_task && !same_task_line(state, session_id, from) {
        return Err(error(
            "different_task",
            "That session's task line is not this session's; name it to adopt it anyway (`langspan adopt SESSION`)",
        ));
    }
    Ok(me)
}

/// Whether both sessions have a task line, and the same one.
pub(super) fn same_task_line(state: &State, one: &str, other: &str) -> bool {
    let task = |id: &str| {
        state
            .activity
            .get(id)
            .and_then(|activity| activity.summary.as_deref())
    };
    task(one).is_some() && task(one) == task(other)
}
