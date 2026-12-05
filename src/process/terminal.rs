use std::{path::Path, process::Command};

pub(crate) fn open_dashboard(
    state: &Path,
    explicit_home: Option<&Path>,
) -> Result<(), crate::Error> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--state-dir")
        .arg(state)
        .args(["dashboard", "--open"]);
    if let Some(home) = explicit_home {
        command.env("HOME", home).env_remove("CLAUDE_CONFIG_DIR");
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
