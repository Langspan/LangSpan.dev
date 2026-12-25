use super::*;

use crate::hook_workspace::{GIT_FAILED, GIT_SLOW, resolve_workspace};
use crate::ids::derived_from;
use crate::ownership::worktree::refusal_in_an_old_folder;

/// Resolves the session identity in `config`'s workspace.
/// The host session keeps its plain LangSpan session where it began; in another workspace
/// it derives `<host>.w<8 hex>` with the plain session as its parent (roadmap A14).
pub(crate) fn enter_session(
    config: &Config,
    source: &str,
    host_session: String,
    parent: Option<String>,
    deadline: impl Into<crate::hook_workspace::HookDeadline>,
) -> (String, Option<String>) {
    if derived_from(&host_session).is_some() {
        return (host_session, parent);
    }
    let nonce = crate::shell::run_nonce();
    let deadline = deadline.into();
    let call = |kind: &str, command| {
        deadline.call(
            &config.state_dir,
            &Request::new(wire_id(kind, &[source, &host_session, &nonce]), command),
        )
    };
    if !config.registered {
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

/// Resolves the workspace (taking `target`'s Git toplevel when available, roadmap A14) and enters the session for that workspace.
pub(crate) fn resolve_and_enter(
    config: &Config,
    source: &str,
    cwd: Option<&str>,
    target: Option<&str>,
    id: (String, Option<String>),
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<Entered, Reply> {
    let target_dir = target
        .filter(|t| t.starts_with('/') && t.len() <= 4096)
        .and_then(|t| Path::new(t).ancestors().skip(1).find(|dir| dir.is_dir()))
        .and_then(Path::to_str);
    not_an_old_folder(target_dir.or(cwd), deadline)?;
    enter_first(config, source, (target_dir, cwd), id, deadline).map(|(entered, _)| entered)
}

fn not_an_old_folder(
    place: Option<&str>,
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<(), Reply> {
    let place = place.filter(|_| deadline.pre_tool);
    let why = place.and_then(|place| refusal_in_an_old_folder(Path::new(place), deadline.by));
    let next = "Nothing goes to main from this folder any more, a newer LangSpan replaced it. Go on in the person's checkout,";
    match why {
        Some(why) => Err(Reply::deny(
            "denied_old_folder",
            (next, &why),
            "an old folder",
        )),
        None => Ok(()),
    }
}

pub(crate) fn resolve_shell<'a>(
    config: &Config,
    source: &str,
    cwd: Option<&'a str>,
    command: &'a str,
    id: (String, Option<String>),
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<(Entered, Option<&'a str>), Reply> {
    let moved = leading_cd(command).filter(|dir| Path::new(dir).is_dir());
    not_an_old_folder(moved.or(cwd), deadline)?;
    if deadline.pre_tool
        && let Some(refused) =
            super::push_route::check(&config.state_dir, command, moved.or(cwd), deadline.by)
    {
        return Err(refused);
    }
    enter_first(config, source, (moved, cwd), id, deadline)
}

fn enter_first<'a>(
    config: &Config,
    source: &str,
    (dir, cwd): (Option<&'a str>, Option<&'a str>),
    (host_session, parent): (String, Option<String>),
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<(Entered, Option<&'a str>), Reply> {
    let resolve = |at| resolve_workspace(config, at, deadline);
    let (resolved, at) = match dir.map(|_| resolve(dir)) {
        Some(Err(reply)) if !matches!(reply.coverage, GIT_FAILED | GIT_SLOW) => (resolve(cwd), cwd),
        Some(of_dir) => (of_dir, dir),
        None => (resolve(cwd), cwd),
    };
    let resolved = resolved.map_err(|reply| {
        let event = match (deadline.pre_tool, config.native_grok) {
            (true, false) => "PreToolUse",
            (false, true) => "PostToolUse",
            _ => return reply,
        };
        let session = format!("{source}.{host_session}");
        super::coordinator_notice::without_git(reply, event, &session, &config.state_dir)
    })?;
    let (host_session, parent) = enter_session(&resolved, source, host_session, parent, deadline);
    Ok(((resolved, host_session, parent), at))
}

pub(crate) type Entered = (Config, String, Option<String>);

pub(super) fn leading_cd(command: &str) -> Option<&str> {
    const PLAIN: &str = "/._-+@,:=%";
    let rest = command.trim_start().strip_prefix("cd")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t']);
    let quoted = rest
        .strip_prefix('\'')
        .and_then(|rest| rest.split_once('\''))
        .filter(|(_, rest)| rest.starts_with([' ', '\t']));
    let end = rest.find([' ', '\t']).unwrap_or(rest.len());
    let (dir, rest) = quoted.unwrap_or(rest.split_at(end));
    let plain = quoted.is_some()
        || dir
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
        assert_eq!(leading_cd("cd '/w x/ö' && ls"), Some("/w x/ö"));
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
            "cd '/w x && cargo fmt",
            "cd 'w x' && cargo fmt",
            "cd '/w'x && cargo fmt",
            "cd '/w'\\''x' && cargo fmt",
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
