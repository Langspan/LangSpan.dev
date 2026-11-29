//! The workspace registrations the coordinator refused because the ID is
//! bound to another root (issue #714). A hook so refused registers no
//! session, so without this the dashboard shows an idle machine while its
//! agents work uncoordinated. The owner keeps the record in memory and adds
//! it to each dashboard view it answers.

use langspan_core::{Command, ErrorCode, Outcome, Refusals, State};

use crate::protocol::Response;

/// The workspace ID and root a request registers, if it registers one.
pub(super) fn registration(command: &Command) -> Option<(String, String)> {
    match command {
        Command::WorkspaceRegister { workspace_id, root } => {
            Some((workspace_id.clone(), root.clone()))
        }
        _ => None,
    }
}

/// Notes `registration` if `response` refused it as a conflict, then gives
/// a dashboard view the recent refusals.
pub(super) fn note(
    refusals: &mut Refusals,
    registration: Option<(String, String)>,
    state: &State,
    response: &mut Response,
    now_ms: u64,
) {
    match &mut response.outcome {
        Outcome::Error { code, .. } if code == ErrorCode::WorkspaceConflict.as_str() => {
            if let Some((workspace_id, root)) = registration {
                refusals.record(workspace_id, root, now_ms);
            }
        }
        Outcome::Dashboard { dashboard } => dashboard.refused_roots = refusals.rows(state, now_ms),
        _ => {}
    }
}
