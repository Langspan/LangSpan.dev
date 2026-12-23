use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{Launched, StartRequest};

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

fn validate(hosts: &[(String, u8)]) -> Result<(), crate::Error> {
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

/// The lead, then every other member.
fn members(hosts: &[(String, u8)]) -> Result<(String, Vec<String>), crate::Error> {
    validate(hosts)?;
    let mut members = hosts
        .iter()
        .flat_map(|(host, count)| std::iter::repeat_n(host.clone(), usize::from(*count)));
    let lead = members
        .next()
        .ok_or("Pick at least one agent to launch a swarm.")?;
    Ok((lead, members.collect()))
}

pub(crate) fn start(launch: &Launch) -> Result<Launched, crate::Error> {
    let (lead, with) = members(launch.hosts)?;
    let request = StartRequest {
        state_dir: launch.state_dir,
        workspace_id: launch.workspace_id,
        root: launch.root,
        exe: launch.exe,
        lead: &lead,
        with: &with,
        size: launch.size,
    };
    #[cfg(unix)]
    {
        super::start_with_goal(&request, &super::Env::current(), launch.goal)
    }
    #[cfg(not(unix))]
    {
        super::start(&request)
    }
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
    pub(crate) fn read(
        root: &Path,
        user: PathBuf,
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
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
}

#[cfg(test)]
mod tests {
    fn hosts(list: &[(&str, u8)]) -> Vec<(String, u8)> {
        list.iter().map(|(h, n)| ((*h).to_owned(), *n)).collect()
    }

    #[test]
    fn the_first_host_leads_and_skips_zero_counts() {
        let (lead, with) = super::members(&hosts(&[
            ("claude-code", 0),
            ("codex", 2),
            ("claude-code", 1),
        ]))
        .expect("valid plan");
        assert_eq!(lead, "codex");
        assert_eq!(with, vec!["codex", "claude-code"]);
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
