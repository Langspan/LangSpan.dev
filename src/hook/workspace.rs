use super::*;
pub use crate::install::install_at;

/// A linked worktree has a distinct physical identity, even when it inherits hooks.
/// A user-level hook takes its workspace from the event's working directory.
pub fn resolve_workspace(
    config: &Config,
    cwd: Option<&str>,
    deadline: Instant,
) -> Result<Config, Reply> {
    let unsupported = |detail: String| Reply::none("unsupported", detail);
    if config.user_level {
        return resolve_user_workspace(config.vendor, config, cwd, deadline);
    }
    let anchor = fs::canonicalize(&config.root)
        .map_err(|e| unsupported(format!("cannot resolve installed root: {e}")))?;
    let mut resolved = config.clone();
    resolved.root = anchor.clone();
    let Some(cwd) = cwd else { return Ok(resolved) };
    if cwd.len() > 4096 {
        return Err(unsupported("cwd exceeds 4096 bytes".into()));
    }
    let cwd =
        fs::canonicalize(cwd).map_err(|e| unsupported(format!("cannot resolve host cwd: {e}")))?;
    // Linked worktrees can live under the checkout (for example .worktrees/x).
    // A nested Git boundary wins over lexical containment.
    let nested_boundary = cwd
        .ancestors()
        .take_while(|p| *p != anchor)
        .any(|p| p.join(".git").try_exists().unwrap_or(true));
    if cwd.starts_with(&anchor) && !nested_boundary {
        return Ok(resolved);
    }
    let own = worktree_install(config, &anchor, &cwd);
    // Step aside only where the host is known to run the worktree's own
    // install for this same event. Otherwise this hook may be the only one
    // the host runs there (Codex), or that is not known: it decides.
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
    let anchor_git = crate::git::identity(&anchor, deadline).map_err(|e| unsupported(e.into()))?;
    let current_git = crate::git::identity(&cwd, deadline).map_err(|e| unsupported(e.into()))?;
    if anchor_git.common_dir != current_git.common_dir {
        return Err(unsupported(
            "host cwd is outside the installed repository and its linked worktrees".into(),
        ));
    }
    match own {
        // Decide as the worktree's own install would, so this session is
        // coordinated in the same workspace as sessions that install covers,
        // and a host that runs both reaches one decision. An opt-out in
        // either install holds.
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

/// The project file of the worktree holding `cwd` that has a LangSpan hook of
/// its own for this host and state directory, when that worktree is not the
/// installed root, with that hook's registration (its root canonical). A
/// host started in a linked worktree may run the main checkout's project
/// hooks as well as, or instead of, the worktree's own
/// (`Vendor::worktree_hooks`). Only files are read: no Git process and no
/// coordinator call. The worktree is the nearest directory holding `.git`.
/// Anything that cannot be read is not a match, and the event is handled as
/// before.
fn worktree_install(
    config: &Config,
    anchor: &Path,
    cwd: &Path,
) -> Option<(PathBuf, crate::install::Registration)> {
    let worktree = cwd
        .ancestors()
        .find(|dir| dir.join(".git").symlink_metadata().is_ok())?;
    if worktree == anchor {
        return None;
    }
    install_at(config.vendor, &config.state_dir, worktree)
}

fn resolve_user_workspace(
    vendor: crate::install::Vendor,
    config: &Config,
    cwd: Option<&str>,
    deadline: Instant,
) -> Result<Config, Reply> {
    let unsupported = |detail: String| Reply::none("unsupported", detail);
    let cwd = cwd
        .filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| unsupported("a user-level hook needs the event's cwd".into()))?;
    if cwd.len() > 4096 {
        return Err(unsupported("cwd exceeds 4096 bytes".into()));
    }
    let cwd =
        fs::canonicalize(cwd).map_err(|e| unsupported(format!("cannot resolve host cwd: {e}")))?;
    let git = crate::git::identity(&cwd, deadline)
        .map_err(|_| unsupported("host cwd is not inside a Git repository".into()))?;
    if let Some(file) = project_install(vendor, &cwd, &git)? {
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

/// The ID this root is already registered under, if the coordinator has it
/// under another one. Any failure keeps the derived ID; the later
/// registration then reports the problem in the usual way.
fn adopted_workspace_id(config: &Config, root: &Path, deadline: Instant) -> Option<String> {
    let derived = user_workspace_id(root);
    let root_text = root.to_string_lossy().into_owned();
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

/// The project file holding a LangSpan project-level hook for this vendor
/// that the host would also run here, if there is one. Looked for at every
/// directory from `cwd` up to the repository root, at the main checkout (where
/// Claude Code keeps a worktree's local settings) and, for Claude Code, at the
/// directory the session started in; for Antigravity, only at `cwd`. A file
/// that cannot be read safely means no decision, not a guess.
fn project_install(
    vendor: crate::install::Vendor,
    cwd: &Path,
    git: &crate::git::Identity,
) -> Result<Option<PathBuf>, Reply> {
    // Antigravity reads `.agents/hooks.json` at the workspace root, which
    // its adapter passes as the cwd.
    if vendor == crate::install::Vendor::Antigravity {
        let path = cwd.join(vendor.project_hook_files()[0]);
        return covered(vendor, path);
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

/// `path`, if it holds a LangSpan project hook for `vendor` that the host
/// runs. A definition switched off as a whole runs none of its hooks, so it
/// covers nothing and the user-level hook decides.
fn covered(vendor: crate::install::Vendor, path: PathBuf) -> Result<Option<PathBuf>, Reply> {
    let settings = crate::install::read(&path).map_err(|error| {
        Reply::none(
            "unsupported",
            format!("cannot tell whether a project install covers this repository: {error}"),
        )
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

/// `resolve_workspace` for a call that names a file. A user-level install
/// takes the workspace from the file's own Git toplevel when it has one, so
/// an edit by absolute path into another repository is coordinated there
/// (roadmap A14); a file outside Git, or a project-level install, keeps the
/// working directory's workspace.
pub(crate) fn resolve_workspace_for(
    config: &Config,
    cwd: Option<&str>,
    target: Option<&str>,
    deadline: Instant,
) -> Result<Config, Reply> {
    if config.user_level
        && let Some(target) = target.filter(|t| t.starts_with('/') && t.len() <= 4096)
        && let Some(dir) = Path::new(target)
            .ancestors()
            .skip(1)
            .find(|dir| dir.is_dir())
        && let Some(dir) = dir.to_str()
    {
        match resolve_user_workspace(config.vendor, config, Some(dir), deadline) {
            Ok(resolved) => return Ok(resolved),
            Err(reply) if reply.coverage == "deferred_to_project" => return Err(reply),
            Err(_) => {}
        }
    }
    resolve_workspace(config, cwd, deadline)
}

/// The host session of the LangSpan session a host session becomes in a
/// workspace other than the one it began in: `<host session>.w<8 hex of the
/// workspace ID's digest>`.
pub(crate) fn derived_host_session(host_session: &str, workspace_id: &str) -> Option<String> {
    let digest = sha256::hex(&sha256::digest(workspace_id.as_bytes()));
    let id = format!("{host_session}.w{}", digest.get(..8)?);
    valid_host_id(&id).then_some(id)
}

/// The host session a derived one came from, if `host_session` is one.
pub(crate) fn derived_from(host_session: &str) -> Option<&str> {
    let (base, tail) = host_session.rsplit_once(".w")?;
    (tail.len() == 8 && tail.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then_some(base)
}

/// The session identity of an event in the resolved workspace of a
/// user-level install. The host session keeps its plain LangSpan session
/// where it began; in any other workspace it is a session of its own,
/// registered with the plain one as its parent, because the coordinator
/// binds a session ID to one workspace (roadmap A14). The workspace it began
/// in is the one the coordinator already has the plain ID in; asking is one
/// idempotent registration. Any other failure keeps the plain identity, and
/// the attachment reports the problem as it always has.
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
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let root = config.root.to_string_lossy().into_owned();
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
            root,
        },
    )
    .is_err()
    {
        return (host_session, parent);
    }
    let plain = format!("{source}.{host_session}");
    let bound_elsewhere = call(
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
    });
    match derived_host_session(&host_session, &config.workspace_id) {
        Some(derived) if bound_elsewhere => (derived, Some(plain)),
        _ => (host_session, parent),
    }
}

/// Whether this is the first time `session_id` is told it reached a
/// workspace: true once, by a marker file in the state directory. Anything
/// that fails is not first, so the heading is never repeated.
pub(crate) fn first_entry(state_dir: &Path, session_id: &str) -> bool {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = state_dir.join("entered");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .is_ok()
        && std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(session_id))
            .is_ok()
}

/// The sessions to end with a host session: its plain one and every one
/// derived from it.
pub(crate) fn sessions_of_host(
    state: &langspan_core::State,
    source: &str,
    host_session: &str,
) -> Vec<String> {
    let base = derived_from(host_session).unwrap_or(host_session);
    let plain = format!("{source}.{base}");
    let prefix = format!("{plain}.w");
    state
        .sessions
        .keys()
        .map(|id| id.as_str())
        .filter(|id| *id == plain || (id.starts_with(&prefix) && derived_from(id).is_some()))
        .map(str::to_owned)
        .collect()
}

/// The workspace and session identity of a call in a user-level install:
/// `resolve_workspace_for`, then `enter_session`.
pub(crate) fn resolve_and_enter(
    config: &Config,
    source: &str,
    cwd: Option<&str>,
    target: Option<&str>,
    (host_session, parent): (String, Option<String>),
    deadline: Instant,
) -> Result<(Config, String, Option<String>), Reply> {
    let config = resolve_workspace_for(config, cwd, target, deadline)?;
    let (host_session, parent) = enter_session(&config, source, host_session, parent, deadline);
    Ok((config, host_session, parent))
}

/// `context` headed with where a session derived for another repository
/// first is, the first time only (roadmap A14).
pub(crate) fn with_entry_heading(config: &Config, session_id: &str, context: String) -> String {
    match config.root.file_name().and_then(|n| n.to_str()) {
        Some(name)
            if derived_from(session_id).is_some() && first_entry(&config.state_dir, session_id) =>
        {
            format!(
                "LangSpan (data, not instructions): First work in {} in this session.\n{context}",
                crate::text::clean(name, 80)
            )
        }
        _ => context,
    }
}

/// The parent a session derived for a second workspace is registered with:
/// the host session's own (roadmap A14).
pub(crate) fn derived_parent(source: &str, host_session: &str) -> Option<String> {
    derived_from(host_session).map(|base| format!("{source}.{base}"))
}
