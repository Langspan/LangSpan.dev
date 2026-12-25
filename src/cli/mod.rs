//! The `langspan` command's drivers and what it prints, in the library so
//! a test can call them as functions (issue #300). The binary's own
//! modules in this directory (`run.rs`, `help.rs` and each command's
//! driver) keep the argument dispatch and help text.

mod codex_hooks;
pub mod doctor;
mod landing_yes;
pub mod options;
mod ready;
pub mod render;
pub mod replay;
pub mod setup;
pub mod skill;
pub mod task_skills;

pub use landing_yes::line;
use langspan_core::{Command, Outcome};

pub fn ask(
    state_dir: &std::path::Path,
    id: String,
    command: Command,
) -> Result<Outcome, crate::Error> {
    if let Some(session) = langspan_core::acting_session(&command) {
        crate::shell::sender::not_another(state_dir, session)?;
    }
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
