//! The `langspan` command's drivers and what it prints, in the library so
//! a test can call them as functions (issue #300). The binary's own
//! modules in this directory (`run.rs`, `help.rs` and each command's
//! driver) keep the argument dispatch and help text.

pub mod conformance;
pub mod doctor;
pub(crate) mod ember;
#[cfg(unix)]
pub(crate) mod exit_signals;
pub mod live;
pub mod options;
pub mod render;
pub mod replay;
mod review;
pub mod setup;

pub use review::run as review;

use langspan_core::{Command, Outcome};

pub fn ask(
    state_dir: &std::path::Path,
    id: String,
    command: Command,
) -> Result<Outcome, crate::Error> {
    crate::landing::ask(state_dir, id, command).map(|response| response.outcome)
}

/// A partial UTF-8 key must return control to the bounded event poll.
/// Crossterm restores the original terminal settings when raw mode ends.
#[cfg(unix)]
fn allow_partial_terminal_input() -> std::io::Result<()> {
    use rustix::termios::{OptionalActions, SpecialCodeIndex, tcgetattr, tcsetattr};
    let input = std::io::stdin();
    let mut mode = tcgetattr(&input)?;
    mode.special_codes[SpecialCodeIndex::VMIN] = 0;
    mode.special_codes[SpecialCodeIndex::VTIME] = 0;
    Ok(tcsetattr(&input, OptionalActions::Now, &mode)?)
}
