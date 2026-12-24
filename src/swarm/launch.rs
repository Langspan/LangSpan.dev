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

#[cfg(unix)]
pub(crate) fn check(
    state_dir: &Path,
    cwd: &Path,
    (hosts, signed_in): (&[String], &[String]),
    show: &dyn Fn(&super::requirements::codex_set::HookSet) -> Result<String, crate::Error>,
) -> Result<serde_json::Value, crate::Error> {
    use super::requirements::{Fix, Requirement, Unmet};
    use crate::install::user_install::detect;
    let repository = cwd.ancestors().any(|dir| dir.join(".git").exists());
    let (workspace_id, root) = if repository {
        let found = crate::hook_workspace::resolve_swarm_workspace_at(state_dir, cwd)?;
        (found.workspace_id, found.root)
    } else {
        let root = cwd.canonicalize()?;
        (crate::ids::user_workspace_id(&root), root)
    };
    let counted: Vec<_> = hosts.iter().map(|host| (host.clone(), 1)).collect();
    let (lead, with) = members(&counted)?;
    let request = StartRequest {
        state_dir,
        workspace_id: &workspace_id,
        root: &root,
        exe: &std::env::current_exe()?,
        lead: &lead,
        with: &with,
        size: (80, 24),
    };
    let env = super::Env {
        look: true,
        signed_in: signed_in.to_vec(),
        ..super::Env::current()
    };
    let missing = match super::ready(&request, &env) {
        Ok(_) => Vec::new(),
        Err(error) => error.downcast::<Unmet>()?.0,
    };
    let git = (!repository).then(|| Requirement {
        why: "This folder is not a Git repository, which a swarm works in.".into(),
        fix: Fix::Run("git init".into()),
    });
    let missing: Vec<_> = (git.map(|need| ("git", need)).into_iter())
        .chain(missing)
        .collect();
    let home = detect::UserHome::new(None)?;
    let mut members = format!("--lead {lead}");
    if !with.is_empty() {
        members.push_str(&format!(" --with {}", with.join(",")));
    }
    let command = |verb: &str, end: &str| {
        let scope = detect::scope(&home, state_dir);
        detect::program_in(&format!("langspan swarm {verb} {members}{scope}{end}"))
    };
    Ok(serde_json::json!({
        "ready": missing.is_empty(),
        "missing": missing.iter().map(|(tool, need)| need.item(tool, show)).collect::<Result<Vec<_>, _>>()?,
        "optional": detect::claude_status_line(&home, state_dir)
            .filter(|_| counted.iter().any(|(host, _)| host == "claude-code")),
        "wait": command("check", " --json --wait"),
        "start": command("start", " --goal GOAL"),
    }))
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
}
