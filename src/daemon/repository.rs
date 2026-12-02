//! The repository a workspace's checkout belongs to, read as the workspace
//! first registers (issue #614). Sessions in linked worktrees are told of
//! each other only once both workspaces are grouped under one repository.
//! The background scan records that too, but under load it can reach a new
//! workspace only after the session there has taken its first turns.

use crate::store::{Execution, Store};
use langspan_core::{Command, Outcome, State};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

/// The most a first registration waits on Git, on the writer's thread. Past
/// it the scan records the repository on its own schedule, as before.
const BUDGET: Duration = Duration::from_millis(500);

/// The workspace `command` registers for the first time, if it does. A
/// workspace already registered is not read again, so a directory outside
/// Git costs its Git calls once, not at every hook run.
pub(super) fn first_registration(state: &State, command: &Command) -> Option<String> {
    match command {
        Command::WorkspaceRegister { workspace_id, .. }
            if !state.workspaces().contains_key(workspace_id) =>
        {
            Some(workspace_id.clone())
        }
        _ => None,
    }
}

/// Record the repository and branch of `registered`, a workspace
/// `first_registration` named, as the scan would, unless one is already
/// recorded. Only for a root that is the top of its checkout, the scan's
/// own rule. Outside Git, or past `BUDGET`, nothing is recorded, and the
/// scan's result stands; a failure is logged, and the registration's own
/// answer stands either way.
pub(super) fn observe_repository(store: &mut Store, registered: Option<String>, now_ms: u64) {
    let Some(workspace_id) = registered.as_deref() else {
        return;
    };
    let state = store.state();
    let Some(root) = state.workspaces().get(workspace_id).map(|w| w.root.clone()) else {
        return;
    };
    if state.workspace_git().contains_key(workspace_id) {
        return;
    }
    let deadline = Instant::now() + BUDGET;
    let identity = match crate::git::identity(Path::new(&root), deadline) {
        Ok(identity) => identity,
        // Git ran and refused: not a checkout, so nothing to group.
        Err(crate::git::GitError::Failed(_)) => return,
        Err(error) => return unrecorded(workspace_id, &error.to_string()),
    };
    let (Ok(registered), Some(common_dir)) =
        (fs::canonicalize(&root), identity.common_dir.to_str())
    else {
        return;
    };
    if registered != identity.root {
        return;
    }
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
    let command = Command::ObserveWorkspaceGit {
        workspace_id: workspace_id.into(),
        repository_id: crate::observer::repository_id(common_dir),
        branch_ref,
    };
    let id = format!(
        "register-git-{}-{now_ms}-{}",
        state.generation(),
        state.workspaces().len()
    );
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
    eprintln!(
        "{}",
        serde_json::json!({"level":"warn","event":"repository_unrecorded","workspace_id":workspace_id,
            "detail":format!("{failure}; the next Git scan records it")})
    );
}
