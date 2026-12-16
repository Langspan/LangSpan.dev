use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

const JOIN_WAIT: Duration = Duration::from_secs(60);
const JOIN_POLL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    pub(crate) swarm_id: String,
    pub(crate) workspace_id: String,
    pub(crate) lead: String,
}

impl Started {
    pub(crate) fn of(launched: &Launched) -> Self {
        Self {
            swarm_id: launched.swarm_id.clone(),
            workspace_id: launched.workspace_id.clone(),
            lead: launched
                .members
                .iter()
                .find(|member| member.lead)
                .map_or_else(String::new, |member| member.session_id.clone()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) started: Option<Started>,
    pub(crate) error: crate::Error,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.started {
            Some(started) => write!(
                f,
                "Swarm {} started, but its goal was not sent: {}",
                started.swarm_id, self.error
            ),
            None => write!(f, "{}", self.error),
        }
    }
}

impl std::error::Error for Failure {}

impl From<crate::Error> for Failure {
    fn from(error: crate::Error) -> Self {
        Self {
            started: None,
            error,
        }
    }
}

#[cfg(test)]
pub(crate) fn goal_request(goal: &str, started: &Started) -> Option<crate::protocol::Request> {
    goal_attempt(goal, started, 0)
}

fn goal_attempt(goal: &str, started: &Started, attempt: u64) -> Option<crate::protocol::Request> {
    let goal = goal.trim();
    if goal.is_empty() {
        return None;
    }
    let attempt = attempt.to_string();
    let mut parts = vec![started.swarm_id.as_str(), started.lead.as_str(), goal];
    if attempt != "0" {
        parts.push(&attempt);
    }
    let id = crate::ids::wire_id("swarm-goal", &parts);
    let command = langspan_core::Command::SendMessage {
        workspace_id: started.workspace_id.clone(),
        from: None,
        to: Some(started.lead.clone()),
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

pub(crate) fn send_goal(
    state_dir: &Path,
    started: &Started,
    goal: &str,
    deadline: Instant,
) -> Result<(), crate::Error> {
    deliver_goal(started, goal, deadline, |request| {
        let response = crate::ipc::client::call(state_dir, request)?;
        Ok((response.outcome, response.replayed))
    })
}

pub(crate) fn deliver_goal(
    started: &Started,
    goal: &str,
    deadline: Instant,
    mut call: impl FnMut(
        &crate::protocol::Request,
    ) -> Result<(langspan_core::Outcome, bool), crate::Error>,
) -> Result<(), crate::Error> {
    let not_joined = langspan_core::ErrorCode::RecipientNotFound.as_str();
    let mut attempt = 0;
    while let Some(request) = goal_attempt(goal, started, attempt) {
        attempt += 1;
        match call(&request)? {
            (langspan_core::Outcome::Error { code, .. }, true) if code == not_joined => {}
            (langspan_core::Outcome::Error { code, .. }, false)
                if code == not_joined && Instant::now() < deadline =>
            {
                crate::process::bounded::wait_for_deadline(
                    (Instant::now() + JOIN_POLL).min(deadline),
                );
            }
            (langspan_core::Outcome::Error { code, .. }, _) if code == not_joined => {
                return Err("its lead has not joined yet. Press Enter to send it again.".into());
            }
            (langspan_core::Outcome::Error { message, .. }, _) => return Err(message.into()),
            _ => return Ok(()),
        }
    }
    Ok(())
}

pub(crate) fn start(launch: &Launch) -> Result<Launched, Failure> {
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
    let started = Started::of(&launched);
    send_goal(
        launch.state_dir,
        &started,
        launch.goal,
        Instant::now() + JOIN_WAIT,
    )
    .map_err(|error| Failure {
        started: Some(started),
        error,
    })?;
    Ok(launched)
}

pub(crate) fn plugin_enabled(layers: &[&serde_json::Value]) -> bool {
    layers.iter().find_map(|settings| {
        settings
            .pointer("/enabledPlugins/langspan@langspan")?
            .as_bool()
    }) == Some(true)
}

pub(crate) struct ClaudeSettings {
    pub(crate) root: PathBuf,
    pub(crate) local_root: PathBuf,
    pub(crate) local: (PathBuf, serde_json::Value),
    pub(crate) shared: (PathBuf, serde_json::Value),
    pub(crate) user: (PathBuf, serde_json::Value),
}

impl ClaudeSettings {
    pub(crate) fn read(root: &Path, user: PathBuf, deadline: Instant) -> Result<Self, crate::Error> {
        let root = std::fs::canonicalize(root)?;
        let mut local_root = root.clone();
        if root.ancestors().any(|dir| dir.join(".git").exists()) {
            let git = crate::git::identity(&root, deadline)?;
            local_root = if git.common_dir.ends_with(".git") {
                git.common_dir.parent().unwrap_or(&git.root).to_owned()
            } else {
                git.root
            };
        }
        let read = |path: PathBuf| -> Result<_, crate::Error> {
            let settings = crate::install::read(&path)?.unwrap_or_default();
            Ok((path, settings))
        };
        Ok(Self {
            local: read(local_root.join(".claude/settings.local.json"))?,
            shared: read(root.join(".claude/settings.json"))?,
            user: read(user)?,
            root,
            local_root,
        })
    }

    pub(crate) fn plugin_enabled(&self) -> bool {
        plugin_enabled(&[&self.local.1, &self.shared.1, &self.user.1])
    }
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

    fn started() -> super::Started {
        super::Started {
            swarm_id: "s1".into(),
            workspace_id: "ws".into(),
            lead: "claude-code.lead".into(),
        }
    }

    #[test]
    fn a_blank_goal_sends_no_message() {
        assert!(super::goal_request("  ", &started()).is_none());
        let request = super::goal_request("Fix flaky tests", &started()).expect("goal message");
        assert!(matches!(
            request.command,
            langspan_core::Command::SendMessage { ref text, .. } if text == "Fix flaky tests"
        ));
    }

    fn run(state: &mut langspan_core::State, command: &langspan_core::Command, id: &str, at: u64) {
        let decision = langspan_core::decide(state, command, id, at);
        assert!(
            !matches!(decision.outcome, langspan_core::Outcome::Error { .. }),
            "{:?}",
            decision.outcome
        );
        for event in &decision.events {
            langspan_core::apply(state, event).expect("apply");
        }
    }

    fn register(session: &str) -> langspan_core::Command {
        langspan_core::Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "ws".into(),
            parent: None,
            headless: false,
        }
    }

    #[test]
    fn the_goal_reaches_only_the_lead_once_it_has_joined() {
        let mut state = langspan_core::State::default();
        let workspace = langspan_core::Command::WorkspaceRegister {
            workspace_id: "ws".into(),
            root: "/repo".into(),
        };
        run(&mut state, &workspace, "r-ws", 100);
        run(&mut state, &register("codex.bystander"), "r-other", 110);
        let request = super::goal_request("Fix flaky tests", &started()).expect("goal message");

        let early = langspan_core::decide(&state, &request.command, &request.request_id, 120);
        assert!(
            matches!(
                early.outcome,
                langspan_core::Outcome::Error { ref code, .. }
                    if code == langspan_core::ErrorCode::RecipientNotFound.as_str()
            ),
            "{:?}",
            early.outcome
        );
        assert!(early.events.is_empty());

        run(&mut state, &register("claude-code.lead"), "r-lead", 130);
        run(&mut state, &request.command, &request.request_id, 140);
        let messages = state.messages().get("ws").expect("workspace messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "Fix flaky tests");
        assert_eq!(
            messages[0].to,
            langspan_core::Recipient::Session {
                session_id: "claude-code.lead".into()
            }
        );
    }

    struct Daemon {
        _dir: TempDir,
        store: crate::store::Store,
    }

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Daemon {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ls-launch-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            let store = crate::store::Store::open(&dir.join("state.sqlite3")).expect("store");
            let mut daemon = Self {
                _dir: TempDir(dir),
                store,
            };
            let workspace = langspan_core::Command::WorkspaceRegister {
                workspace_id: "ws".into(),
                root: "/repo".into(),
            };
            daemon.ok(&workspace, "r-ws");
            daemon.ok(&register("codex.bystander"), "r-other");
            daemon
        }

        fn send(
            &mut self,
            request: &crate::protocol::Request,
        ) -> Result<(langspan_core::Outcome, bool), crate::Error> {
            let now = crate::time::clock::now_ms();
            let done = self
                .store
                .execute(&request.request_id, &request.command, &request.command, now)
                .expect("execute");
            Ok((done.outcome, done.replayed))
        }

        fn ok(&mut self, command: &langspan_core::Command, id: &str) {
            let request = crate::protocol::Request::new(id, command.clone());
            let (outcome, _) = self.send(&request).expect("send");
            assert!(
                !matches!(outcome, langspan_core::Outcome::Error { .. }),
                "{outcome:?}"
            );
        }

        fn goals(&mut self) -> Vec<String> {
            let status = crate::protocol::Request::new("status", langspan_core::Command::Status);
            let (outcome, _) = self.send(&status).expect("status");
            let langspan_core::Outcome::Status { state, .. } = outcome else {
                panic!("{outcome:?}");
            };
            state
                .messages()
                .get("ws")
                .map(|messages| messages.iter().map(|m| m.text.clone()).collect())
                .unwrap_or_default()
        }
    }

    #[test]
    fn a_lead_that_joins_while_the_goal_waits_gets_it_once_through_the_store() {
        let mut daemon = Daemon::new("waits");
        let mut calls = 0;
        super::deliver_goal(
            &started(),
            "Fix flaky tests",
            std::time::Instant::now() + std::time::Duration::from_secs(5),
            |request| {
                calls += 1;
                if calls == 2 {
                    daemon.ok(&register("claude-code.lead"), "r-lead");
                }
                daemon.send(request)
            },
        )
        .expect("the goal reaches the lead once it joins");
        assert_eq!(calls, 2);
        super::deliver_goal(
            &started(),
            "Fix flaky tests",
            std::time::Instant::now(),
            |request| daemon.send(request),
        )
        .expect("a retry replays the delivery");
        assert_eq!(daemon.goals(), vec!["Fix flaky tests"]);
    }

    #[test]
    fn enter_after_the_wait_ran_out_delivers_the_goal_exactly_once() {
        let mut daemon = Daemon::new("late");
        let error = super::deliver_goal(
            &started(),
            "Fix flaky tests",
            std::time::Instant::now(),
            |request| daemon.send(request),
        )
        .expect_err("the lead has not joined");
        assert!(error.to_string().contains("has not joined"), "{error}");

        daemon.ok(&register("claude-code.lead"), "r-lead");
        for _ in 0..2 {
            super::deliver_goal(
                &started(),
                "Fix flaky tests",
                std::time::Instant::now(),
                |request| daemon.send(request),
            )
            .expect("Enter sends the goal to the lead that joined late");
        }
        assert_eq!(daemon.goals(), vec!["Fix flaky tests"]);
    }

    #[test]
    fn a_failure_after_start_names_the_started_swarm() {
        let failure = super::Failure {
            started: Some(started()),
            error: "socket closed".into(),
        };
        assert_eq!(
            failure.to_string(),
            "Swarm s1 started, but its goal was not sent: socket closed"
        );
        let before: super::Failure = crate::Error::from("no tmux").into();
        assert!(before.started.is_none());
        assert_eq!(before.to_string(), "no tmux");
    }

    #[test]
    fn the_plugin_setting_nearest_the_workspace_wins() {
        let on = serde_json::json!({"enabledPlugins": {"langspan@langspan": true}});
        let off = serde_json::json!({"enabledPlugins": {"langspan@langspan": false}});
        let none = serde_json::json!({});
        assert!(super::plugin_enabled(&[&none, &none, &on]));
        assert!(!super::plugin_enabled(&[&off, &none, &on]));
        assert!(super::plugin_enabled(&[&none, &on, &off]));
        assert!(!super::plugin_enabled(&[&none, &none, &none]));
    }
}
