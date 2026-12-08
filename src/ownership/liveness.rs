use langspan_core::{Command, Outcome};
use std::{collections::BTreeSet, path::Path, time::Instant};

/// `live_sessions` for a workspace named by its ID.
pub(super) fn live_in(
    state_dir: &Path,
    workspace_id: &str,
    deadline: Instant,
) -> Result<BTreeSet<String>, crate::Error> {
    let request = crate::protocol::Request::new(
        "read",
        Command::Recap {
            workspace_id: workspace_id.into(),
            tag: None,
            since: None,
        },
    );
    let response = crate::ipc::client::call_until(state_dir, &request, deadline)
        .map_err(|e| format!("coordinator: {e}"))?;
    match response.outcome {
        Outcome::Recap { recap } => Ok(recap
            .sessions
            .into_iter()
            .filter(|session| {
                !session.ended && session.liveness != Some(langspan_core::LivenessStatus::Exited)
            })
            .map(|session| session.session_id)
            .collect()),
        other => Err(format!("coordinator answered {other:?}").into()),
    }
}
