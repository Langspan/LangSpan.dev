//! Hand an approved interactive session to the existing local dashboard.
use super::{UserHome, brand};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::process::Command;

/// Ask a yes-or-no question; only "y" or "yes" on a line of its own is yes.
fn confirm(question: &str) -> Result<bool, crate::Error> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut choice = String::new();
    std::io::stdin().lock().take(256).read_line(&mut choice)?;
    Ok(choice.len() < 256
        && choice.ends_with('\n')
        && matches!(choice.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// The typed guide's last step: the terminal interface, in the terminal setup ran in.
pub(super) fn offer_live(state: &Path) -> Result<(), crate::Error> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Ok(());
    }
    brand::heading("Watch your agents");
    println!("LangSpan shows each agent's work, and what it held, in this terminal.");
    println!("Press q to come back to the shell. Run langspan to open it again.");
    if confirm("Open LangSpan now? [y/N] ")? {
        crate::cli::live::run(state)?;
    }
    Ok(())
}

pub(super) fn offer_dashboard(home: &UserHome, state: &Path) -> Result<(), crate::Error> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Ok(());
    }
    brand::heading("Live dashboard");
    println!("Watch agent sessions and file edits in your browser.");
    println!("Keep this terminal open while watching. Ctrl-C stops the dashboard.");
    if !confirm("Open the local dashboard now? [y/N] ")? {
        return Ok(());
    }
    // Replace the wizard so the dashboard owns this terminal and Ctrl-C.
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--state-dir")
        .arg(state)
        .args(["dashboard", "--open"]);
    if home.explicit() {
        command
            .env("HOME", &home.home)
            .env_remove("CLAUDE_CONFIG_DIR");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("The dashboard exited with {status}.").into())
        }
    }
}
