use super::*;
pub use crate::install::install_at;

use crate::hook_workspace::{resolve_user_workspace, resolve_workspace};

/// Returns the base host session if `host_session` is derived (`<base>.w<8 hex>`).
fn derived_from(host_session: &str) -> Option<&str> {
    let (base, tail) = host_session.rsplit_once(".w")?;
    (tail.len() == 8 && tail.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then_some(base)
}

/// Text no other hook run has, for the ID of a request this run alone makes.
pub(crate) fn run_nonce() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    )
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
    let nonce = run_nonce();
    let deadline = deadline.into();
    let call = |kind: &str, command| {
        deadline.call(
            &config.state_dir,
            &Request::new(wire_id(kind, &[source, &host_session, &nonce]), command),
        )
    };
    if !config.registered
        && call(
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
    let derived = crate::ids::workspace_session(&host_session, &config.workspace_id);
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
    state
        .sessions()
        .keys()
        .map(|id| id.as_str())
        .filter(|id| *id == plain || derived_from(id) == Some(plain.as_str()))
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

pub(crate) fn resolve_shell<'a>(
    config: &Config,
    source: &str,
    cwd: Option<&'a str>,
    command: &'a str,
    id: (String, Option<String>),
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<(Entered, Option<&'a str>), Reply> {
    if config.user_level
        && let Some(dir) = leading_cd(command).filter(|dir| Path::new(dir).is_dir())
        && let Ok(resolved) = resolve_workspace(config, Some(dir), deadline)
    {
        let (host_session, parent) = enter_session(&resolved, source, id.0, id.1, deadline);
        return Ok(((resolved, host_session, parent), Some(dir)));
    }
    Ok((
        resolve_and_enter(config, source, cwd, None, id, deadline)?,
        cwd,
    ))
}

pub(crate) type Entered = (Config, String, Option<String>);

fn leading_cd(command: &str) -> Option<&str> {
    const PLAIN: &str = "/._-+@,:=%";
    let rest = command.trim_start().strip_prefix("cd")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t']);
    let end = rest.find([' ', '\t']).unwrap_or(rest.len());
    let (dir, rest) = rest.split_at(end);
    let plain = dir
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || PLAIN.contains(c));
    if !dir.starts_with('/') || dir.len() > 4096 || !plain {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t']).strip_prefix("&&")?;
    let moves = rest
        .split(|c: char| c.is_whitespace() || ";&|()`$<>{}".contains(c))
        .any(|word| matches!(word, "cd" | "pushd" | "popd" | "source" | "eval"));
    (!rest.trim().is_empty() && !moves).then_some(dir)
}

/// Prepends the first-work heading when a derived session enters another repository (roadmap A14).
pub(crate) fn with_entry_heading(config: &Config, session_id: &str, context: String) -> String {
    let Some(name) = config.root.file_name().and_then(|n| n.to_str()) else {
        return context;
    };
    let dir = config.state_dir.join("entered");
    if derived_from(session_id).is_some()
        && crate::fs::local::private_directories(&dir).is_ok()
        && crate::fs::local::new_private_file(&dir.join(session_id)).is_ok()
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

#[cfg(test)]
mod leading_cd_tests {
    use super::leading_cd;

    #[test]
    fn a_plain_absolute_cd_then_and_names_the_directory() {
        assert_eq!(
            leading_cd("cd /work/lane-1 && cargo fmt --all"),
            Some("/work/lane-1")
        );
        assert_eq!(
            leading_cd("  cd\t/w/x_y.z  &&  sh fmt.sh a.rs"),
            Some("/w/x_y.z")
        );
    }

    #[test]
    fn anything_else_runs_where_the_event_says() {
        for command in [
            "cd /w",
            "cd /w &&",
            "cd /w; cargo fmt",
            "cd /w || cargo fmt",
            "cd w && cargo fmt",
            "cd ~/w && cargo fmt",
            "cd $HOME/w && cargo fmt",
            "cd \"/w x\" && cargo fmt",
            "cd /w* && cargo fmt",
            "cdx /w && cargo fmt",
            "cd /w && cd /v && cargo fmt",
            "cd /w && (cd /v && cargo fmt)",
            "cd /w && pushd /v && cargo fmt",
            "cd /w && source env.sh && cargo fmt",
            "cd /w && eval \"$X\"",
            "cargo fmt && cd /w",
        ] {
            assert_eq!(leading_cd(command), None, "{command}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sessions_of_host;
    use langspan_core::{Command, Event, Outcome, State};

    /// A subagent's own ID can start with `w`, so in another repository its
    /// session's ID starts and ends as a derived session of its parent does.
    #[test]
    fn a_subagents_session_in_another_repository_is_not_its_parents() {
        let mut state = State::default();
        langspan_core::apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let derived = |host: &str| crate::ids::workspace_session(host, "repo").unwrap();
        let own = ["agent".to_owned(), derived("agent")];
        let subagent = ["agent.w1".to_owned(), derived("agent.w1")];
        let mut commands = vec![Command::WorkspaceRegister {
            workspace_id: "repo".into(),
            root: "/repo".into(),
        }];
        commands.extend(
            own.iter()
                .chain(&subagent)
                .map(|name| Command::SessionRegister {
                    session_id: format!("claude-code.{name}"),
                    workspace_id: "repo".into(),
                    parent: None,
                    headless: false,
                }),
        );
        for (n, command) in (1..).zip(&commands) {
            let decision = langspan_core::decide(&state, command, &format!("r{n}"), n);
            assert!(!matches!(decision.outcome, Outcome::Error { .. }));
            for event in &decision.events {
                langspan_core::apply(&mut state, event).unwrap();
            }
        }
        for (asked, expected) in [("agent", own), ("agent.w1", subagent)] {
            let mut expected = expected.map(|name| format!("claude-code.{name}"));
            let mut found = sessions_of_host(&state, "claude-code", asked);
            expected.sort();
            found.sort();
            assert_eq!(found, expected);
        }
    }
}
