use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

/// `/usr/bin/git` on a Mac only starts the Git of the chosen developer tools, which
/// doubles the time of each call.
fn behind_apples_git() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let first = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())?;
    if first != Path::new("/usr/bin/git") || std::env::var_os("DEVELOPER_DIR").is_some() {
        return None;
    }
    let tools = std::fs::read_link("/var/db/xcode_select_link").ok()?;
    Some(tools.join("usr/bin/git")).filter(|git| git.is_file())
}

pub(crate) fn command() -> Command {
    static GIT: OnceLock<PathBuf> = OnceLock::new();
    Command::new(GIT.get_or_init(|| behind_apples_git().unwrap_or_else(|| "git".into())))
}
