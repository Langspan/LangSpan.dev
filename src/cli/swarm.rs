//! The workspace and terminal arguments to the swarm launcher.
use langspan::cli::options::no_unused_options;
use langspan::hook::{self, Config};
use langspan::install::Vendor;
use langspan::swarm::{self, StartRequest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const USAGE: &str =
    "usage: langspan swarm start --lead HOST [--with HOST,...], swarm stop or swarm view [SWARM]";

/// Select the project or user hook that will run when the agents start.
/// Its resolver owns the workspace ID, including for linked worktrees.
fn workspace(state: &Path) -> Result<Config, langspan::Error> {
    if cfg!(windows) {
        return Err("Swarms require tmux on macOS, Linux or WSL (ADR 0055). On native Windows, start each agent by hand.".into());
    }
    let vendor = Vendor::ClaudeCode;
    let cwd = std::env::current_dir()?.canonicalize()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let git = if cwd.ancestors().any(|dir| dir.join(".git").exists()) {
        Some(langspan::git::identity(&cwd, deadline)?)
    } else {
        None
    };
    let main = git
        .as_ref()
        .filter(|git| git.common_dir.ends_with(".git"))
        .and_then(|git| git.common_dir.parent());
    let project = cwd
        .ancestors()
        .take_while(|dir| git.as_ref().is_none_or(|git| dir.starts_with(&git.root)))
        .chain(main)
        .find_map(|dir| hook::install_at(vendor, state, dir));
    let config = match project {
        Some((_, registration)) => Config::new(
            state.into(),
            registration.workspace_id,
            registration.root,
            vendor,
        ),
        None => Config {
            user_level: true,
            ..Config::new(state.into(), "", PathBuf::new(), vendor)
        },
    };
    let cwd = cwd.to_str().ok_or("The workspace path must be UTF-8.")?;
    hook::resolve_workspace(&config, Some(cwd), deadline).map_err(|reply| reply.detail.into())
}

pub(super) fn run(
    state: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    match words {
        ["start"] => {
            let lead = options
                .remove("--lead")
                .ok_or("swarm start requires --lead HOST")?;
            let with = options.remove("--with").map_or_else(Vec::new, |list| {
                list.split(',').map(str::to_owned).collect()
            });
            no_unused_options(options)?;
            let workspace = workspace(state)?;
            let launched = swarm::start(&StartRequest {
                state_dir: state,
                workspace_id: &workspace.workspace_id,
                root: &workspace.root,
                exe: &std::env::current_exe()?,
                lead: &lead,
                with: &with,
                size: crossterm::terminal::size().unwrap_or((80, 24)),
            })?;
            if let Err(error) = swarm::save_choice(state, &swarm::Choice { lead, with }) {
                eprintln!("Could not remember the swarm size: {error}");
            }
            if json {
                println!("{}", serde_json::to_string(&launched)?);
            } else {
                println!(
                    "Started swarm {} with {} agent(s).",
                    launched.swarm_id,
                    launched.members.len()
                );
                swarm::attach(&launched)?;
            }
        }
        ["stop"] => {
            no_unused_options(options)?;
            let stopped = swarm::stop(state, &workspace(state)?.workspace_id)?;
            if json {
                println!("{}", serde_json::to_string(&stopped)?);
            } else {
                println!(
                    "Stopped swarm {}. Closed {} pane(s).",
                    stopped.swarm_id,
                    stopped.killed.len()
                );
                if !stopped.left.is_empty() {
                    println!("Panes left open: {}", stopped.left.join(", "));
                }
            }
        }
        ["view", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
            if json {
                return Err("swarm view needs an interactive terminal; omit --json".into());
            }
            return langspan::cli::live::swarm(state, id.first().copied());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
}
