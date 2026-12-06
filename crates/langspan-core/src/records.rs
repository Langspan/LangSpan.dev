//! What a hook reports after the fact, moved whole out of `decide_checked`
//! and `apply` so they stay under their length limits: a wait for a holder,
//! a refusal, and a turn's token counts (issue #92).

use crate::{Command, CoreError, Decision, Event, SessionId, State, WorkspaceId, admission};
use crate::{policy, usage};

pub(crate) fn decide(state: &State, command: &Command, now_ms: u64) -> Result<Decision, CoreError> {
    match command {
        Command::RecordWait {
            session_id,
            paths,
            holder_session_id,
            waited_ms,
            result,
            changed,
            input_digest,
        } => policy::decide_wait(
            state,
            policy::WaitReport {
                session_id,
                paths,
                holder_session_id: holder_session_id.as_ref(),
                waited_ms: *waited_ms,
                result: *result,
                changed,
                input_digest: input_digest.as_ref(),
            },
            now_ms,
        ),
        Command::RecordRefusal {
            session_id,
            kind,
            paths,
            peer_session_id,
            renamed,
        } => admission::decide_record_refusal(
            state,
            session_id,
            kind,
            paths,
            peer_session_id,
            renamed,
            now_ms,
        ),
        _ => usage::decide_record_usage(state, command, now_ms),
    }
}

pub(crate) fn apply(state: &mut State, event: &Event) -> Result<(), CoreError> {
    match event {
        Event::WriteWaited {
            session_id,
            workspace_id,
            paths,
            holder_session_id,
            waited_ms,
            ..
        } => {
            policy::validate_waited(
                state,
                &SessionId::from(session_id.as_str()),
                &WorkspaceId::from(workspace_id.as_str()),
                paths,
                holder_session_id.as_ref(),
                *waited_ms,
            )?;
            crate::swarm::wait_notice(state, event);
            Ok(())
        }
        Event::UsageRecorded { model, .. } => usage::apply_usage_recorded(model.as_deref()),
        _ => Ok(()),
    }
}
