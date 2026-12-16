use std::path::Path;

use super::{Choice, Launched, StartRequest};

#[derive(Debug, Clone)]
pub struct Launch<'a> {
    pub state_dir: &'a Path,
    pub workspace_id: &'a str,
    pub root: &'a Path,
    pub exe: &'a Path,
    pub size: (u16, u16),
    pub goal: &'a str,
    pub hosts: &'a [(String, u8)],
}

pub(crate) fn workspace(
    state_dir: &Path,
    cwd: Option<&Path>,
) -> Result<crate::hosts::port::Config, crate::Error> {
    match cwd {
        Some(cwd) => crate::hook_workspace::resolve_swarm_workspace_at(state_dir, cwd),
        None => crate::hook_workspace::resolve_swarm_workspace(state_dir),
    }
}

pub(crate) fn validate(hosts: &[(String, u8)]) -> Result<(), crate::Error> {
    let mut total: usize = 0;
    for (host, count) in hosts {
        if *count == 0 {
            continue;
        }
        if !super::supports_host(host) {
            return Err(format!("{host} cannot launch in a swarm yet.").into());
        }
        total += usize::from(*count);
    }
    if total == 0 {
        return Err("Pick at least one agent to launch a swarm.".into());
    }
    if total > langspan_core::MAX_SWARM {
        return Err(format!(
            "Pick at most {} agents total to launch a swarm (currently {total}).",
            langspan_core::MAX_SWARM
        )
        .into());
    }
    Ok(())
}

pub(crate) fn choice(hosts: &[(String, u8)]) -> Result<Choice, crate::Error> {
    validate(hosts)?;
    let mut members = hosts
        .iter()
        .flat_map(|(host, count)| std::iter::repeat_n(host.clone(), usize::from(*count)));
    let lead = members
        .next()
        .ok_or("Pick at least one agent to launch a swarm.")?;
    Ok(Choice {
        lead,
        with: members.collect(),
    })
}

pub(crate) fn goal_request(
    goal: &str,
    workspace_id: &str,
    swarm_id: &str,
) -> Option<crate::protocol::Request> {
    let goal = goal.trim();
    if goal.is_empty() {
        return None;
    }
    let id = crate::ids::wire_id("swarm-goal", &[swarm_id, goal]);
    let command = langspan_core::Command::SendMessage {
        workspace_id: workspace_id.to_owned(),
        from: None,
        to: None,
        text: goal.to_owned(),
        paths: Vec::new(),
        to_paths: Vec::new(),
        to_symbol: None,
        remote: false,
        sender_source: None,
        now: false,
    };
    Some(crate::protocol::Request::new(id, command))
}

pub fn start(launch: &Launch) -> Result<Launched, crate::Error> {
    let choice = choice(launch.hosts)?;
    let mut launched = super::start(&StartRequest {
        state_dir: launch.state_dir,
        workspace_id: launch.workspace_id,
        root: launch.root,
        exe: launch.exe,
        lead: &choice.lead,
        with: &choice.with,
        size: launch.size,
    })?;
    if let Err(error) = super::save_choice(launch.state_dir, &choice) {
        launched
            .notices
            .push(format!("Could not remember the swarm size: {error}"));
    }
    if let Some(request) = goal_request(launch.goal, &launched.workspace_id, &launched.swarm_id) {
        let response = crate::ipc::client::call(launch.state_dir, &request)?;
        if let langspan_core::Outcome::Error { message, .. } = response.outcome {
            return Err(format!(
                "Swarm {} started, but its goal was not sent: {message}",
                launched.swarm_id
            )
            .into());
        }
    }
    Ok(launched)
}

#[cfg(test)]
mod tests {
    fn hosts(list: &[(&str, u8)]) -> Vec<(String, u8)> {
        list.iter().map(|(h, n)| ((*h).to_owned(), *n)).collect()
    }

    #[test]
    fn choice_leads_with_the_first_host_and_skips_zero_counts() {
        let choice = super::choice(&hosts(&[
            ("claude-code", 0),
            ("codex", 2),
            ("claude-code", 1),
        ]))
        .expect("valid plan");
        assert_eq!(choice.lead, "codex");
        assert_eq!(choice.with, vec!["codex", "claude-code"]);
    }

    #[test]
    fn an_empty_plan_or_one_over_the_limit_is_refused() {
        let none = super::validate(&hosts(&[("codex", 0)])).expect_err("no agents");
        assert!(none.to_string().contains("at least one agent"), "{none}");
        let over = langspan_core::MAX_SWARM + 1;
        let many = super::validate(&hosts(&[("codex", u8::try_from(over).expect("small"))]))
            .expect_err("too many agents");
        assert!(
            many.to_string().contains(&format!("currently {over}")),
            "{many}"
        );
    }

    #[test]
    fn an_unknown_host_is_refused_by_name() {
        let error = super::validate(&hosts(&[("not-a-host", 1)])).expect_err("unknown host");
        assert!(error.to_string().contains("not-a-host"), "{error}");
    }

    #[test]
    fn a_blank_goal_sends_no_message() {
        assert!(super::goal_request("  ", "ws", "s1").is_none());
        let request = super::goal_request("Fix flaky tests", "ws", "s1").expect("goal message");
        assert!(matches!(
            request.command,
            langspan_core::Command::SendMessage { ref text, .. } if text == "Fix flaky tests"
        ));
    }
}
