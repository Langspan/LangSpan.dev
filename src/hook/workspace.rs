use super::*;
pub use crate::install::install_at;

use crate::hook_workspace::{resolve_user_workspace, resolve_workspace};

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
    deadline: impl Into<crate::hook_workspace::HookDeadline>,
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
    let deadline = deadline.into();
    let call = |kind: &str, command| {
        deadline.call(
            &config.state_dir,
            &Request::new(wire_id(kind, &[source, &host_session, &nonce]), command),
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
    deadline: crate::hook_workspace::HookDeadline,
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
