mod deadline;
pub(crate) use deadline::HookDeadline;
#[cfg(test)]
mod tests;

use crate::{
    hosts::{
        port::{Config, Reply},
        vendor::Vendor,
    },
    ids::{user_workspace_id, wire_id},
    install::install_at,
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

fn unsupported(detail: impl Into<String>) -> Reply {
    Reply::none("unsupported", detail)
}

fn canonical_cwd(cwd: &str) -> Result<PathBuf, Reply> {
    if cwd.len() > 4096 {
        return Err(unsupported("cwd exceeds 4096 bytes"));
    }
    fs::canonicalize(cwd).map_err(|e| unsupported(format!("cannot resolve host cwd: {e}")))
}

/// A linked worktree has a distinct physical identity, even when it inherits hooks.
/// A user-level hook takes its workspace from the event's working directory.
pub(crate) fn resolve_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: impl Into<HookDeadline>,
) -> Result<Config, Reply> {
    let deadline = deadline.into();
    resolve_event_workspace(config, cwd, deadline, None)
}

pub(crate) fn resolve_swarm_workspace(state: &Path) -> Result<Config, crate::Error> {
    if cfg!(windows) {
        return Err("Swarms require tmux on macOS, Linux or WSL (ADR 0055). On native Windows, start each agent by hand.".into());
    }
    let cwd = std::env::current_dir()?;
    resolve_swarm_workspace_at(state, &cwd)
}

pub(crate) fn resolve_swarm_workspace_at(state: &Path, cwd: &Path) -> Result<Config, crate::Error> {
    if cfg!(windows) {
        return Err("Swarms require tmux on macOS, Linux or WSL (ADR 0055). On native Windows, start each agent by hand.".into());
    }
    let cwd = cwd.canonicalize()?;
    #[cfg(unix)]
    let budget = crate::tmux::TmuxEnv::current().call_timeout();
    #[cfg(not(unix))]
    let budget = std::time::Duration::from_secs(3);
    let deadline = Instant::now() + budget;
    let git = if cwd.ancestors().any(|dir| dir.join(".git").exists()) {
        Some(crate::git::identity(&cwd, deadline)?)
    } else {
        None
    };
    let main = git
        .as_ref()
        .filter(|git| git.common_dir.ends_with(".git"))
        .and_then(|git| git.common_dir.parent());
    let cwd_text = cwd.to_str().ok_or("The workspace path must be UTF-8.")?;
    let resolve = |config: Config| {
        resolve_workspace(&config, Some(cwd_text), deadline)
            .map_err(|reply| crate::Error::from(reply.detail))
    };
    let project = |vendor: Vendor| {
        let main_only = vendor.worktree_hooks() == crate::install::WorktreeHooks::MainOnly
            && git
                .as_ref()
                .zip(main)
                .is_some_and(|(git, main)| git.root != main);
        cwd.ancestors()
            .take_while(|dir| {
                !main_only && git.as_ref().is_none_or(|git| dir.starts_with(&git.root))
            })
            .chain(main.filter(|_| !vendor.project_hooks_at_cwd_only()))
            .find_map(|dir| install_at(vendor, state, dir))
            .map(|(_, reg)| {
                resolve(Config::new(
                    state.into(),
                    reg.workspace_id,
                    reg.root,
                    vendor,
                ))
            })
            .transpose()
    };
    let mut selected: Option<Config> = None;
    for vendor in Vendor::ALL.into_iter().filter(|v| v.supports_swarm()) {
        if let Some(config) = project(vendor)? {
            if let Some(first) = &selected {
                if first.workspace_id != config.workspace_id || first.root != config.root {
                    return Err(format!(
                        "{} uses workspace {} at {}, and {} uses {} at {}. Configure both project hooks for the same workspace before starting a swarm.",
                        crate::hosts::display_name(first.vendor.name()),
                        first.workspace_id,
                        first.root.display(),
                        crate::hosts::display_name(vendor.name()),
                        config.workspace_id,
                        config.root.display()
                    )
                    .into());
                }
            } else {
                selected = Some(config);
            }
        }
    }
    selected.map_or_else(
        || {
            resolve(Config {
                user_level: true,
                ..Config::new(state.into(), "", PathBuf::new(), Vendor::ClaudeCode)
            })
        },
        Ok,
    )
}

pub(crate) fn resolve_event_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: HookDeadline,
    event: Option<&str>,
) -> Result<Config, Reply> {
    if config.user_level {
        return resolve_user_event(config, cwd, deadline, event);
    }
    let anchor = fs::canonicalize(&config.root)
        .map_err(|e| unsupported(format!("cannot resolve installed root: {e}")))?;
    let mut resolved = config.clone();
    resolved.root = anchor.clone();
    let Some(cwd) = cwd else { return Ok(resolved) };
    let cwd = canonical_cwd(cwd)?;
    let nested_boundary = cwd
        .ancestors()
        .take_while(|p| *p != anchor)
        .any(|p| p.join(".git").try_exists().unwrap_or(true));
    if cwd.starts_with(&anchor) && !nested_boundary {
        return Ok(resolved);
    }
    let own = cwd
        .ancestors()
        .find(|dir| dir.join(".git").symlink_metadata().is_ok())
        .filter(|worktree| *worktree != anchor)
        .and_then(|worktree| install_at(config.vendor, &config.state_dir, worktree));
    if let Some((file, _)) = &own
        && config.vendor.worktree_hooks() == crate::install::WorktreeHooks::Both
    {
        return Err(Reply::none(
            "deferred_to_worktree",
            format!(
                "the LangSpan hook installed in {} covers this worktree",
                file.display()
            ),
        ));
    }
    let anchor_git = crate::git::identity(&anchor, deadline.by).map_err(unsupported)?;
    let current_git = crate::git::identity(&cwd, deadline.by).map_err(unsupported)?;
    if anchor_git.common_dir != current_git.common_dir {
        return Err(unsupported(
            "host cwd is outside the installed repository and its linked worktrees",
        ));
    }
    match own {
        Some((_, registration)) if registration.root == current_git.root => {
            resolved.workspace_id = registration.workspace_id;
            resolved.share_prompt &= registration.share_prompt;
            resolved.code_briefing &= registration.code_briefing;
            resolved.presence &= registration.presence.shown;
            resolved.outline_reads &= registration.outline_reads;
            resolved.usage &= registration.usage;
            resolved.presence_window_ms = registration.presence.window_ms();
        }
        _ => {
            resolved.workspace_id = wire_id(
                "worktree",
                &[&config.workspace_id, &current_git.root.to_string_lossy()],
            );
        }
    }
    resolved.root = current_git.root;
    Ok(resolved)
}

pub(crate) fn resolve_user_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: HookDeadline,
) -> Result<Config, Reply> {
    resolve_user_event(config, cwd, deadline, None)
}

fn resolve_user_event(
    config: &Config,
    cwd: Option<&str>,
    deadline: HookDeadline,
    event: Option<&str>,
) -> Result<Config, Reply> {
    let root = user_event_root(config.vendor, cwd, deadline.by, event, !config.native_grok)?;
    let mut resolved = config.clone();
    let adopted = adopted_workspace_id(config, &root, deadline);
    resolved.registered = adopted.is_some();
    resolved.workspace_id = adopted.unwrap_or_else(|| user_workspace_id(&root));
    resolved.root = root;
    Ok(resolved)
}

pub(crate) fn user_hook_root(
    vendor: Vendor,
    cwd: Option<&str>,
    deadline: Instant,
) -> Result<PathBuf, Reply> {
    user_event_root(vendor, cwd, deadline, None, true)
}

fn user_event_root(
    vendor: Vendor,
    cwd: Option<&str>,
    deadline: Instant,
    event: Option<&str>,
    defer: bool,
) -> Result<PathBuf, Reply> {
    let cwd = cwd
        .filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| unsupported("a user-level hook needs the event's cwd"))?;
    let cwd = canonical_cwd(cwd)?;
    let git = match crate::git::identity_if_repository(&cwd, deadline) {
        Ok(Some(git)) => git,
        Ok(None) => return Err(unsupported("host cwd is not inside a Git repository")),
        Err(crate::git::GitError::TimedOut) => {
            return Err(unsupported(
                "Git did not answer within the hook's budget, so host cwd could not be placed",
            ));
        }
        Err(error) => {
            return Err(unsupported(format!(
                "Git could not place host cwd: {error}"
            )));
        }
    };
    if defer && let Some(file) = project_install(vendor, &cwd, &git, event)? {
        return Err(Reply::none(
            "deferred_to_project",
            format!(
                "a project-level LangSpan hook in {} covers this repository",
                file.display()
            ),
        ));
    }
    Ok(git.root)
}

/// Registers this root and returns the ID the coordinator has it under. The request is this
/// run's own, so the answer is never an earlier run's receipt.
fn adopted_workspace_id(config: &Config, root: &Path, deadline: HookDeadline) -> Option<String> {
    let derived = user_workspace_id(root);
    let root_text = root.to_string_lossy().into_owned();
    let response = deadline
        .call(
            &config.state_dir,
            &Request::new(
                wire_id(
                    "workspace",
                    &[&derived, &root_text, &crate::hook::run_nonce()],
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

/// Returns the project file holding a LangSpan project-level hook for `vendor` that the host
/// would also run here, if there is one. An unreadable file fails closed with no decision.
fn project_install(
    vendor: Vendor,
    cwd: &Path,
    git: &crate::git::Identity,
    event: Option<&str>,
) -> Result<Option<PathBuf>, Reply> {
    if vendor.project_hooks_at_cwd_only() {
        return vendor
            .project_hook_files()
            .first()
            .map_or(Ok(None), |file| covered(vendor, cwd, file, event));
    }
    let mut roots: Vec<PathBuf> = cwd
        .ancestors()
        .take_while(|dir| dir.starts_with(&git.root))
        .map(Path::to_path_buf)
        .collect();
    if git.common_dir.file_name().and_then(|n| n.to_str()) == Some(".git")
        && let Some(main) = git.common_dir.parent()
    {
        roots.push(main.to_path_buf());
    }
    if let Some(dir) = vendor.extra_project_root() {
        roots.push(dir);
    }
    for root in roots {
        for file in vendor.project_hook_files() {
            if let Some(path) = covered(vendor, &root, file, None)? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

/// Returns `path` if it holds an active LangSpan project hook for `vendor`.
fn covered(
    vendor: Vendor,
    root: &Path,
    file: &str,
    event: Option<&str>,
) -> Result<Option<PathBuf>, Reply> {
    let path = root.join(file);
    let settings = crate::install::read(&path).map_err(|error| {
        unsupported(format!(
            "cannot tell whether a project install covers this repository: {error}"
        ))
    })?;
    Ok(settings
        .filter(|settings| !crate::install::switched_off(vendor, settings))
        .filter(|settings| {
            if vendor == Vendor::Antigravity {
                return event
                    .zip(std::env::current_exe().ok())
                    .is_some_and(|(event, exe)| {
                        crate::install::agy::covers(settings, root, event, &exe)
                    });
            }
            !crate::install::managed_hooks(settings, |hook| {
                crate::install::is_managed_for(vendor, hook)
            })
            .is_empty()
        })
        .map(|_| path))
}
