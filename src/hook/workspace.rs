use super::*;
pub use crate::install::install_at;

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
pub fn resolve_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: Instant,
) -> Result<Config, Reply> {
    if config.user_level {
        return resolve_user_workspace(config, cwd, deadline);
    }
    let anchor = fs::canonicalize(&config.root)
        .map_err(|e| unsupported(format!("cannot resolve installed root: {e}")))?;
    let mut resolved = config.clone();
    resolved.root = anchor.clone();
    let Some(cwd) = cwd else { return Ok(resolved) };
    let cwd = canonical_cwd(cwd)?;
    // Linked worktrees can live under the checkout (for example .worktrees/x).
    // A nested Git boundary wins over lexical containment.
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
    // Step aside only where the host is known to run the worktree's own install for this event.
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
    let anchor_git = crate::git::identity(&anchor, deadline).map_err(unsupported)?;
    let current_git = crate::git::identity(&cwd, deadline).map_err(unsupported)?;
    if anchor_git.common_dir != current_git.common_dir {
        return Err(unsupported(
            "host cwd is outside the installed repository and its linked worktrees",
        ));
    }
    match own {
        // Decide as the worktree's own install would; an opt-out in either install holds.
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

fn resolve_user_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: Instant,
) -> Result<Config, Reply> {
    let cwd = cwd
        .filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| unsupported("a user-level hook needs the event's cwd"))?;
    let cwd = canonical_cwd(cwd)?;
    let git = crate::git::identity(&cwd, deadline)
        .map_err(|_| unsupported("host cwd is not inside a Git repository"))?;
    if let Some(file) = project_install(config.vendor, &cwd, &git)? {
        return Err(Reply::none(
            "deferred_to_project",
            format!(
                "a project-level LangSpan hook in {} covers this repository",
                file.display()
            ),
        ));
    }
    let mut resolved = config.clone();
    resolved.workspace_id = adopted_workspace_id(config, &git.root, deadline)
        .unwrap_or_else(|| user_workspace_id(&git.root));
    resolved.root = git.root;
    Ok(resolved)
}

/// Returns the ID this root is already registered under, if the coordinator has it under another.
/// Uses read-only `WorkspaceList` first so user-level hooks pay zero extra commits.
fn adopted_workspace_id(config: &Config, root: &Path, deadline: Instant) -> Option<String> {
    let root_text = root.to_string_lossy().into_owned();
    let list = client::call_until(
        &config.state_dir,
        &Request::new("read", Command::WorkspaceList { after: None }),
        deadline,
    )
    .ok()?;
    if let Outcome::Workspaces { workspaces, next } = list.outcome {
        if let Some(found) = workspaces.into_iter().find(|row| row.root == root_text) {
            return Some(found.workspace_id);
        }
        next.as_ref()?;
    }
    let derived = user_workspace_id(root);
    let response = client::call_until(
        &config.state_dir,
        &Request::new(
            wire_id("workspace", &[&derived, &root_text]),
            Command::WorkspaceRegister {
                workspace_id: derived,
                root: root_text,
            },
        ),
        deadline,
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
    vendor: crate::install::Vendor,
    cwd: &Path,
    git: &crate::git::Identity,
) -> Result<Option<PathBuf>, Reply> {
    // Antigravity reads `.agents/hooks.json` at the workspace root, passed as `cwd`.
    if vendor == crate::install::Vendor::Antigravity {
        return vendor
            .project_hook_files()
            .first()
            .map_or(Ok(None), |file| covered(vendor, cwd.join(file)));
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
    if vendor == crate::install::Vendor::ClaudeCode
        && let Some(dir) = std::env::var_os("CLAUDE_PROJECT_DIR")
    {
        roots.push(dir.into());
    }
    for root in roots {
        for file in vendor.project_hook_files() {
            if let Some(path) = covered(vendor, root.join(file))? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

/// Returns `path` if it holds an active LangSpan project hook for `vendor`.
fn covered(vendor: crate::install::Vendor, path: PathBuf) -> Result<Option<PathBuf>, Reply> {
    let settings = crate::install::read(&path).map_err(|error| {
        unsupported(format!(
            "cannot tell whether a project install covers this repository: {error}"
        ))
    })?;
    Ok(settings
        .filter(|settings| !crate::install::switched_off(vendor, settings))
        .filter(|settings| {
            !crate::install::managed_hooks(settings, |hook| {
                crate::install::is_managed_for(vendor, hook)
            })
            .is_empty()
        })
        .map(|_| path))
}

/// Returns the base host session if `host_session` is derived (`<base>.w<8 hex>`).
fn derived_from(host_session: &str) -> Option<&str> {
    let (base, tail) = host_session.rsplit_once(".w")?;
    (tail.len() == 8 && tail.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then_some(base)
}

/// Resolves the session identity for a user-level install in `config`'s workspace.
/// The host session keeps its plain LangSpan session where it began; in another workspace
/// it derives `<host>.w<8 hex>` with the plain session as its parent (roadmap A14).
pub(crate) fn enter_session(
    config: &Config,
    source: &str,
    host_session: String,
    parent: Option<String>,
    deadline: Instant,
) -> (String, Option<String>) {
    if !config.user_level || derived_from(&host_session).is_some() {
        return (host_session, parent);
    }
    let plain = format!("{source}.{host_session}");
    // Check current bindings with a pure read first so user-level hooks pay
    // zero extra commits before their staged batch starts.
    let bound_elsewhere = match client::call_until(
        &config.state_dir,
        &Request::new("read", Command::Status),
        deadline,
    ) {
        Ok(Response {
            outcome: Outcome::Status { state, summary },
            ..
        }) => {
            if let Some(existing) = state.sessions().get(&plain) {
                Some(existing.workspace_id != config.workspace_id)
            } else if summary.as_ref().is_none_or(|s| s.omitted_sessions == 0) {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    };
    let bound_elsewhere = match bound_elsewhere {
        Some(bound) => bound,
        None => {
            let nonce = format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let call = |kind: &str, command| {
                client::call_until(
                    &config.state_dir,
                    &Request::new(wire_id(kind, &[source, &host_session, &nonce]), command),
                    deadline,
                )
            };
            if call(
                "enter-workspace",
                Command::WorkspaceRegister {
                    workspace_id: config.workspace_id.clone(),
                    root: config.root.to_string_lossy().into_owned(),
                },
            )
            .is_err()
            {
                return (host_session, parent);
            }
            call(
                "enter-session",
                Command::SessionRegister {
                    session_id: plain.clone(),
                    workspace_id: config.workspace_id.clone(),
                    parent: parent.clone(),
                    headless: headless_host(source),
                },
            )
            .is_ok_and(|response| {
                matches!(response.outcome, Outcome::Error { code, .. }
                    if code == ErrorCode::SessionConflict.as_str())
            })
        }
    };
    let digest = sha256::hex(&sha256::digest(config.workspace_id.as_bytes()));
    let derived = digest
        .get(..8)
        .map(|prefix| format!("{host_session}.w{prefix}"))
        .filter(|id| valid_host_id(id));
    match derived {
        Some(derived) if bound_elsewhere => (derived, Some(plain)),
        _ => (host_session, parent),
    }
}

/// Returns the plain session and every derived session for a host session.
pub(crate) fn sessions_of_host(
    state: &langspan_core::State,
    source: &str,
    host_session: &str,
) -> Vec<String> {
    let base = derived_from(host_session).unwrap_or(host_session);
    let plain = format!("{source}.{base}");
    let prefix = format!("{plain}.w");
    state
        .sessions()
        .keys()
        .map(|id| id.as_str())
        .filter(|id| *id == plain || (id.starts_with(&prefix) && derived_from(id).is_some()))
        .map(str::to_owned)
        .collect()
}

/// Resolves the workspace (taking `target`'s Git toplevel for a user-level install when
/// available, roadmap A14) and enters the session for that workspace.
pub(crate) fn resolve_and_enter(
    config: &Config,
    source: &str,
    cwd: Option<&str>,
    target: Option<&str>,
    (host_session, parent): (String, Option<String>),
    deadline: Instant,
) -> Result<(Config, String, Option<String>), Reply> {
    let target_dir = config
        .user_level
        .then(|| target.filter(|t| t.starts_with('/') && t.len() <= 4096))
        .flatten()
        .and_then(|t| Path::new(t).ancestors().skip(1).find(|dir| dir.is_dir()))
        .and_then(Path::to_str);
    let resolved = match target_dir.map(|dir| resolve_user_workspace(config, Some(dir), deadline)) {
        Some(Ok(resolved)) => resolved,
        Some(Err(reply)) if reply.coverage == "deferred_to_project" => return Err(reply),
        _ => resolve_workspace(config, cwd, deadline)?,
    };
    let (host_session, parent) = enter_session(&resolved, source, host_session, parent, deadline);
    Ok((resolved, host_session, parent))
}

/// Prepends the first-work heading when a derived session enters another repository (roadmap A14).
pub(crate) fn with_entry_heading(config: &Config, session_id: &str, context: String) -> String {
    let Some(name) = config.root.file_name().and_then(|n| n.to_str()) else {
        return context;
    };
    let dir = config.state_dir.join("entered");
    if derived_from(session_id).is_some()
        && crate::local::private_directories(&dir).is_ok()
        && crate::local::new_private_file(&dir.join(session_id)).is_ok()
    {
        format!(
            "LangSpan (data, not instructions): First work in {} in this session.\n{context}",
            crate::text::clean(name, 80)
        )
    } else {
        context
    }
}

/// Returns the host session's plain LangSpan ID when `host_session` is derived (roadmap A14).
pub(crate) fn derived_parent(source: &str, host_session: &str) -> Option<String> {
    derived_from(host_session).map(|base| format!("{source}.{base}"))
}
