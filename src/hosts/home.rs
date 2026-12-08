use crate::Error;
use std::path::PathBuf;

pub(crate) fn check_config_dir(variable: &str, personal: &str) -> Result<(), Error> {
    let refused = || {
        format!(
            "Set {variable} to the agents' own absolute sign-in directory outside ~/{personal}."
        )
    };
    let dir = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?.join(personal);
    if !dir.is_dir() || dir.starts_with(home.canonicalize().unwrap_or(home)) {
        return Err(refused().into());
    }
    Ok(())
}

/// The worker's process home. `cursor-agent status` in a fresh
/// `CURSOR_CONFIG_DIR` still answers with the owner's account, so the
/// sign-in is the home directory itself, and it must not be the owner's.
pub(crate) fn cursor_home() -> Result<PathBuf, Error> {
    let refused = || {
        "Set CURSOR_HOME to the agents' own absolute directory. It must not be the home directory or ~/.cursor."
            .to_string()
    };
    let dir = std::env::var_os("CURSOR_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?;
    let home = home.canonicalize().unwrap_or(home);
    let personal = home.join(".cursor");
    let personal = personal.canonicalize().unwrap_or(personal);
    if !dir.is_dir() || dir == home || dir == personal || dir.starts_with(&personal) {
        return Err(refused().into());
    }
    Ok(dir)
}
