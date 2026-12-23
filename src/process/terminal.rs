use std::process::Command;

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

/// Runs a program the person works in on this terminal, until it ends.
#[cfg(unix)]
pub(crate) fn hand_over(
    program: impl AsRef<std::ffi::OsStr>,
    configure: impl FnOnce(&mut Command),
) -> std::io::Result<std::process::ExitStatus> {
    let mut command = Command::new(program);
    configure(&mut command);
    command.status()
}
