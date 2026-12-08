//! The repository a workspace's checkout belongs to, read as the workspace
//! first registers (issue #614). Sessions in linked worktrees are told of
//! each other only once both workspaces are grouped under one repository.
//! The background scan records that too, but under load it can reach a new
//! workspace only after the session there has taken its first turns.

use crate::store::{Execution, Store};
use langspan_core::{Command, Outcome};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const BUDGET: Duration = Duration::from_millis(500);

pub(super) fn read(workspace_id: &str, root: &str) -> Option<Command> {
    let deadline = Instant::now() + BUDGET;
    let identity = match crate::git::identity(Path::new(root), deadline) {
        Ok(identity) => identity,
        Err(crate::git::GitError::Failed(_)) => return None,
        Err(error) => {
            unrecorded(workspace_id, &error.to_string());
            return None;
        }
    };
    if identity.root != Path::new(root) {
        return None;
    }
    let common_dir = identity.common_dir.to_str()?;
    let branch_ref = crate::git::output(
        &identity.root,
        &["branch", "--show-current"],
        deadline,
        4096,
    )
    .ok()
    .and_then(|bytes| String::from_utf8(bytes).ok())
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
    .map(|name| format!("refs/heads/{name}"));
    Some(Command::ObserveWorkspaceGit {
        workspace_id: workspace_id.into(),
        repository_id: crate::git::observer::repository_id(common_dir),
        branch_ref,
    })
}

pub(super) fn record(store: &mut Store, command: Command, now_ms: u64) {
    let Command::ObserveWorkspaceGit { workspace_id, .. } = &command else {
        return;
    };
    let id = super::internal_request_id("register-git", store.state().generation(), now_ms);
    let failure = match store.execute(&id, &command, &command, now_ms) {
        Ok(Execution {
            outcome: Outcome::Error { code, message },
            ..
        }) => format!("{code}: {message}"),
        Ok(_) => return,
        Err(error) => error.to_string(),
    };
    unrecorded(workspace_id, &failure);
}

/// Log why a new workspace's repository was not recorded as it registered.
fn unrecorded(workspace_id: &str, failure: &str) {
    crate::text::log_line::log_json(
        &serde_json::json!({"level":"warn","event":"repository_unrecorded","workspace_id":workspace_id,
            "detail":format!("{failure}; the next Git scan records it")}),
    );
}
