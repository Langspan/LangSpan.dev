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
mod swarm_control;
pub mod live {
    pub use super::swarm_control::swarm;
    pub fn run(state: &std::path::Path) -> Result<u8, crate::Error> {
        super::setup::open_live(state)
    }
}
pub mod options;
pub mod render;
pub mod replay;
mod review;
pub mod setup;
pub mod skill;
mod swarm;
pub mod task_skills;
#[cfg(unix)]
pub(crate) mod terminal;
mod touches;

pub use dispatch_attempts::{dispatch_attempt, dispatch_status};
pub use review::run as review;
pub use swarm::{run as swarm, wait_for_assignment};

use crate::hook::{self, Config};
use langspan_core::{Command, Outcome};
use std::path::Path;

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
pub(crate) fn swarm_workspace(state: &Path) -> Result<Config, crate::Error> {
    crate::hook_workspace::resolve_swarm_workspace(state)
}
