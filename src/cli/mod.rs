//! The `langspan` command's drivers and what it prints, in the library so
//! a test can call them as functions (issue #300). The binary's own
//! modules in this directory (`run.rs`, `help.rs` and each command's
//! driver) keep the argument dispatch and help text.

pub mod conformance;
pub(crate) mod demo;
mod dispatch_attempts;
pub mod doctor;
#[cfg(unix)]
pub(crate) mod exit_signals;
mod ledger;
pub mod live;
pub mod options;
pub mod render;
pub mod replay;
mod review;
pub mod setup;
pub mod skill;
pub mod task_skills;
#[cfg(unix)]
pub(crate) mod terminal;
mod touches;

pub use dispatch_attempts::{dispatch_attempt, dispatch_status};
pub use review::run as review;

use crate::hook::{self, Config};
use crate::install::Vendor;
use langspan_core::{Command, Outcome};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn report(
    kind: &str,
    options: &mut std::collections::BTreeMap<String, String>,
    json: bool,
    now_s: i64,
) -> Result<String, crate::Error> {
    if kind == "ledger" {
        ledger::command(options, json, now_s)
    } else {
        touches::command(options, json)
    }
}

pub fn run_demo(executable: &Path, out: &mut dyn std::io::Write) -> Result<(), crate::Error> {
    crate::cli::demo::run(executable, out, |input, config| {
        hook::claude_code::run(input, config)
    })
}

pub fn ask(
    state_dir: &std::path::Path,
    id: String,
    command: Command,
) -> Result<Outcome, crate::Error> {
    crate::checks::landing::ask(state_dir, id, command).map(|response| response.outcome)
}

/// A partial UTF-8 key must return control to the bounded event poll.
/// Crossterm restores the original terminal settings when raw mode ends.
#[cfg(unix)]
pub(crate) fn allow_partial_terminal_input() -> std::io::Result<()> {
    use rustix::termios::{OptionalActions, SpecialCodeIndex, tcgetattr, tcsetattr};
    let input = std::io::stdin();
    let mut mode = tcgetattr(&input)?;
    mode.special_codes[SpecialCodeIndex::VMIN] = 0;
    mode.special_codes[SpecialCodeIndex::VTIME] = 0;
    Ok(tcsetattr(&input, OptionalActions::Now, &mode)?)
}

/// Select the project or user hook that will run when the agents start.
/// Its resolver owns the workspace ID, including for linked worktrees.
pub fn swarm_workspace(state: &Path) -> Result<Config, crate::Error> {
    if cfg!(windows) {
        return Err("Swarms require tmux on macOS, Linux or WSL (ADR 0055). On native Windows, start each agent by hand.".into());
    }
    let cwd = std::env::current_dir()?.canonicalize()?;
    #[cfg(unix)]
    let budget = crate::tmux::TmuxEnv::current().call_timeout();
    #[cfg(not(unix))]
    let budget = std::time::Duration::from_secs(3);
    let deadline = Instant::now() + budget;
    let git = if cwd.ancestors().any(|dir| dir.join(".git").exists()) {
        Some(crate::git::identity(&cwd, deadline)?)
    } else {
        None
    };
    let main = git
        .as_ref()
        .filter(|git| git.common_dir.ends_with(".git"))
        .and_then(|git| git.common_dir.parent());
    let cwd_text = cwd.to_str().ok_or("The workspace path must be UTF-8.")?;
    let resolve = |config: Config| {
        crate::hook_workspace::resolve_workspace(&config, Some(cwd_text), deadline)
            .map_err(|reply| crate::Error::from(reply.detail))
    };
    let project = |vendor: Vendor| {
        let main_only = vendor.worktree_hooks() == crate::install::WorktreeHooks::MainOnly
            && git
                .as_ref()
                .zip(main)
                .is_some_and(|(git, main)| git.root != main);
        cwd.ancestors()
            .take_while(|dir| {
                !main_only && git.as_ref().is_none_or(|git| dir.starts_with(&git.root))
            })
            .chain(main.filter(|_| !vendor.project_hooks_at_cwd_only()))
            .find_map(|dir| hook::install_at(vendor, state, dir))
            .map(|(_, reg)| {
                resolve(Config::new(
                    state.into(),
                    reg.workspace_id,
                    reg.root,
                    vendor,
                ))
            })
            .transpose()
    };
    let mut selected: Option<Config> = None;
    for vendor in Vendor::ALL.into_iter().filter(|v| v.supports_swarm()) {
        if let Some(config) = project(vendor)? {
            if let Some(first) = &selected {
                if first.workspace_id != config.workspace_id || first.root != config.root {
                    return Err(format!(
                        "{} uses workspace {} at {}, and {} uses {} at {}. Configure both project hooks for the same workspace before starting a swarm.",
                        crate::hosts::display_name(first.vendor.name()), first.workspace_id, first.root.display(),
                        crate::hosts::display_name(vendor.name()), config.workspace_id, config.root.display()
                    ).into());
                }
            } else {
                selected = Some(config);
            }
        }
    }
    selected.map_or_else(
        || {
            resolve(Config {
                user_level: true,
                ..Config::new(state.into(), "", PathBuf::new(), Vendor::ClaudeCode)
            })
        },
        Ok,
    )
}
