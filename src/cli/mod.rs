//! The `langspan` command's drivers and what it prints, in the library so
//! a test can call them as functions (issue #300). The binary's own
//! modules in this directory (`run.rs`, `help.rs` and each command's
//! driver) keep the argument dispatch and help text.

pub mod conformance;
pub(crate) mod demo;
mod dispatch_attempts;
pub mod doctor;
mod ledger;
pub mod options;
pub mod render;
pub mod replay;
mod review;
pub mod setup;
pub mod skill;
mod swarm;
mod swarm_view;
pub mod task_skills;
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

/// Asks a yes or no question on the terminal; an empty answer means
/// `default`, and a closed input means no.
fn confirmed(question: &str, default: bool) -> Result<bool, crate::Error> {
    use std::io::{BufRead, Read, Write};
    std::io::stderr().write_all(question.as_bytes())?;
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().take(256).read_line(&mut answer)?;
    Ok(answer.ends_with('\n')
        && match answer.trim().to_ascii_lowercase().as_str() {
            "" => default,
            "y" | "yes" => true,
            _ => false,
        })
}

/// Select the project or user hook that will run when the agents start.
/// Its resolver owns the workspace ID, including for linked worktrees.
pub(crate) fn swarm_workspace(state: &Path) -> Result<Config, crate::Error> {
    crate::hook_workspace::resolve_swarm_workspace(state)
}
