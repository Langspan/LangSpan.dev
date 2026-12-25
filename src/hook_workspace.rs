mod deadline;
pub(crate) use deadline::HookDeadline;
#[cfg(test)]
pub(crate) mod tests;

use crate::{
    hosts::port::{Config, Reply},
    ids::{user_workspace_id, wire_id},
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

pub(crate) const NO_REPOSITORY: &str = "no_repository";

pub(crate) const GIT_FAILED: &str = "git_failed";

pub(crate) const GIT_SLOW: &str = "git_slow";

fn unsupported(detail: impl Into<String>) -> Reply {
    Reply::none("unsupported", detail)
}

fn canonical_cwd(cwd: &str) -> Result<PathBuf, Reply> {
    if cwd.len() > 4096 {
        return Err(unsupported("cwd exceeds 4096 bytes"));
    }
    fs::canonicalize(cwd).map_err(|e| unsupported(format!("cannot resolve host cwd: {e}")))
}

/// `reply`, with a sentence for the model where a session starts in no repository.
pub(crate) fn told_at_start(reply: Reply, event: &str) -> Reply {
    if reply.coverage != NO_REPOSITORY || event != "SessionStart" {
        return reply;
    }
    let stdout = Reply::told(event, OUTSIDE);
    Reply { stdout, ..reply }
}

const OUTSIDE: &str = "This folder is not in a Git repository, so LangSpan does not coordinate your edits here with other agents.";

/// The workspace is the repository, or the linked worktree, that `cwd` is in.
pub(crate) fn resolve_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: impl Into<HookDeadline>,
) -> Result<Config, Reply> {
    let deadline = deadline.into();
    let folder = cwd.map(|cwd| crate::git::agents::of(Path::new(cwd)));
    if let (Some(Err(why)), true) = (folder, deadline.pre_tool) {
        let why = ("Stop, and tell the person:", &*why.to_string());
        let gone = "a folder without its repository";
        return Err(Reply::deny("denied_no_repository", why, gone));
    }
    let root = event_root(cwd, deadline.by)?;
    let mut resolved = config.clone();
    let adopted = adopted_workspace_id(config, &root, deadline.first());
    resolved.registered = adopted.is_some();
    resolved.workspace_id = adopted.unwrap_or_else(|| user_workspace_id(&root));
    resolved.root = root;
    Ok(resolved)
}

pub(crate) fn event_root(cwd: Option<&str>, deadline: Instant) -> Result<PathBuf, Reply> {
    let cwd = cwd
        .filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| unsupported("the event names no cwd"))?;
    let cwd = canonical_cwd(cwd)?;
    match crate::git::identity_if_repository(&cwd, deadline) {
        Ok(Some(git)) => Ok(git.root),
        Ok(None) => Err(Reply::none(
            NO_REPOSITORY,
            "host cwd is not inside a Git repository",
        )),
        Err(crate::git::GitError::TimedOut) => Err(Reply::none(
            GIT_SLOW,
            "Git did not answer within the hook's budget",
        )),
        Err(error) => match error.to_string() {
            said if said.contains("must be run in a work tree") => {
                Err(unsupported(format!("Git could not place host cwd: {said}")))
            }
            said => Err(Reply::none(GIT_FAILED, format!("Git says: {said}"))),
        },
    }
}

/// Returns the ID this root is registered under. The request ID is new, so no old receipt answers.
pub(crate) fn adopted_workspace_id(
    config: &Config,
    root: &Path,
    deadline: HookDeadline,
) -> Option<String> {
    let derived = user_workspace_id(root);
    let root_text = root.to_string_lossy().into_owned();
    let response = deadline
        .call(
            &config.state_dir,
            &Request::new(
                wire_id(
                    "workspace",
                    &[&derived, &root_text, &crate::shell::run_nonce()],
                ),
                Command::WorkspaceRegister {
                    workspace_id: derived,
                    root: root_text,
                },
            ),
        )
        .ok()?;
    match response.outcome {
        Outcome::Workspace { workspace } => Some(workspace.workspace_id),
        _ => None,
    }
}
