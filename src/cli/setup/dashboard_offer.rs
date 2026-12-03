//! Hand an approved interactive session to LangSpan Live, in the same terminal.
use super::{UserHome, brand};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::process::Command;

pub(super) fn offer_dashboard(home: &UserHome, state: &Path) -> Result<(), crate::Error> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Ok(());
    }
    brand::heading("Watch your agents");
    println!("LangSpan Live shows each agent's work, and what LangSpan held, in this terminal.");
    println!("Press q in Live to come back to the shell.");
    print!("Open LangSpan Live now? [y/N] ");
    std::io::stdout().flush()?;
    let mut choice = String::new();
    std::io::stdin().lock().take(256).read_line(&mut choice)?;
    let accepted = choice.len() < 256
        && choice.ends_with('\n')
        && matches!(choice.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    if !accepted {
        return Ok(());
    }
    // Replace the wizard so Live owns this terminal and Ctrl-C.
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--state-dir")
        .arg(state)
        .arg("live");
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
            Err(format!("LangSpan Live exited with {status}.").into())
        }
    }
}
