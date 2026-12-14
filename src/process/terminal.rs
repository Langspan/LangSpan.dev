use std::{path::Path, process::Command};

#[cfg(unix)]
pub(crate) fn replace(
    program: impl AsRef<std::ffi::OsStr>,
    configure: impl FnOnce(&mut Command),
) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    configure(&mut command);
    command.exec()
}

pub(crate) fn handoff_to_self(
    configure: impl FnOnce(&mut Command),
) -> std::io::Result<std::process::ExitStatus> {
    let program = std::env::current_exe()?;
    #[cfg(unix)]
    {
        Err(replace(program, configure))
    }
    #[cfg(not(unix))]
    {
        let mut command = Command::new(program);
        configure(&mut command);
        command.status()
    }
}

pub(crate) fn open_dashboard(
    state: &Path,
    explicit_home: Option<&Path>,
) -> Result<(), crate::Error> {
    let status = handoff_to_self(|command| {
        command
            .arg("--state-dir")
            .arg(state)
            .args(["dashboard", "--open"]);
        if let Some(home) = explicit_home {
            command.env("HOME", home).env_remove("CLAUDE_CONFIG_DIR");
        }
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("The dashboard exited with {status}.").into())
    }
}
