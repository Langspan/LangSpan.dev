use super::*;
use crate::ipc::client::ClientError;
use langspan_core::State;

pub(super) fn registered(
    config: &Config,
    host: &str,
    deadline: Instant,
) -> Result<String, ClientError> {
    let source = config.vendor.name();
    let plain = format!("{source}.{host}");
    if !config.user_level {
        return Ok(plain);
    }
    let select = |state: &State| {
        let workspace = state
            .workspaces()
            .values()
            .find(|w| std::path::Path::new(&w.root) == config.root)?;
        let derived = crate::ids::workspace_session(host, &workspace.workspace_id)
            .map(|id| format!("{source}.{id}"));
        [Some(plain.clone()), derived]
            .into_iter()
            .flatten()
            .find(|id| {
                state
                    .sessions()
                    .get(id.as_str())
                    .is_some_and(|s| s.workspace_id == workspace.workspace_id)
            })
    };
    let ask = |cmd| {
        client::call_until(
            &config.state_dir,
            &Request::new("watch-session", cmd),
            deadline,
        )
        .map(|r| r.outcome)
    };
    let (state, summary) = client::status_with(ask, &["workspaces"])?;
    if let Some(session) = select(&state) {
        return Ok(session);
    }
    if summary.omitted_sessions > 0
        && let Some(session) = select(&client::read_all(ask)?)
    {
        return Ok(session);
    }
    Err(ClientError::Refused(
        "the prompt session is not registered in this workspace".into(),
    ))
}
