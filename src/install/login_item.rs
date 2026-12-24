//! The login item that earlier versions started the coordinator with: a
//! LaunchAgent on macOS, a `systemd --user` unit on Linux. Nothing writes one
//! any more. The managers are not asked: they restart a coordinator only when
//! it fails, so with the file gone nothing starts it again.

use crate::install::user_install::detect::UserHome;
use std::path::{Path, PathBuf};

const MARKER: &str = "Written by `langspan setup`; `langspan uninstall --apply` removes it.";

fn place(home: &UserHome) -> PathBuf {
    if cfg!(target_os = "macos") {
        return (home.home).join("Library/LaunchAgents/dev.langspan.coordinator.plist");
    }
    home.env_path("XDG_CONFIG_HOME")
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.home.join(".config"))
        .join("systemd/user/langspan.service")
}

fn state_dir_in(text: &str) -> Option<PathBuf> {
    let after = text.split_once("--state-dir")?.1;
    if let Some(list) = after.strip_prefix("</string>") {
        let value = list.split_once("<string>")?.1.split_once("</string>")?.0;
        let plain = [("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'")]
            .iter()
            .fold(value.to_owned(), |text, (name, sign)| {
                text.replace(&format!("&{name};"), sign)
            });
        return Some(plain.replace("&amp;", "&").into());
    }
    let value = after.strip_prefix(" \"")?.split_once('"')?.0;
    Some(value.into())
}

pub(crate) enum Item {
    Ours { path: PathBuf, state_dir: PathBuf },
    AnotherPrograms(PathBuf),
}

pub(crate) fn find(home: &UserHome) -> Option<Item> {
    let path = place(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let named = text.contains(MARKER).then(|| state_dir_in(&text)).flatten();
    Some(match named {
        Some(state_dir) => Item::Ours { path, state_dir },
        None => Item::AnotherPrograms(path),
    })
}

pub(crate) fn that_starts(home: &UserHome, wanted: &Path) -> Option<PathBuf> {
    match find(home)? {
        Item::Ours { path, state_dir } => {
            crate::install::same_directory(&state_dir, wanted).then_some(path)
        }
        Item::AnotherPrograms(_) => None,
    }
}

pub(crate) fn remove(path: &Path) -> std::io::Result<()> {
    if let (Some(folder), Some(name)) = (path.parent(), path.file_name())
        && cfg!(target_os = "linux")
    {
        let _ = std::fs::remove_file(folder.join("default.target.wants").join(name));
    }
    std::fs::remove_file(path)
}
