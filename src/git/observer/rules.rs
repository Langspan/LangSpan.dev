use super::Limits;
use crate::git::GitError;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

type Asked = Result<Option<Sparse>, GitError>;

/// Whether a setting names a sparse checkout: Git then takes a file it has
/// left out as present once one is there, without a word in its index.
pub(super) type Sparse = bool;

/// A link's own stamp says nothing of the file it leads to.
pub(super) fn behind_links(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| path.is_symlink() || path.parent().is_some_and(Path::is_symlink))
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect()
}

/// The files the configuration includes: one that is missing or empty is no
/// origin of a setting, yet matters once it is written.
fn included(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    paths: &mut Vec<PathBuf>,
) -> Result<Option<()>, GitError> {
    let arguments = [
        "config",
        "--show-origin",
        "--type=path",
        "-z",
        "--get-regexp",
        r"^include(if\..*)?\.path$",
    ];
    let (_, includes) =
        crate::git::run_with_env(root, &arguments, &[], deadline, limits.max_git_output_bytes)?;
    let mut records = includes.split(|byte| *byte == 0).map(std::str::from_utf8);
    while let (Some(origin), Some(entry)) = (records.next(), records.next()) {
        let (Ok(origin), Ok(entry)) = (origin, entry) else {
            return Ok(None);
        };
        let Some((_, file)) = entry.split_once('\n') else {
            continue;
        };
        let beside = root.join(origin.strip_prefix("file:").unwrap_or_default());
        paths.push(beside.parent().unwrap_or(root).join(file));
    }
    Ok(Some(()))
}

pub(super) fn configuration(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    paths: &mut Vec<PathBuf>,
) -> Asked {
    let ask = |args: &[&str]| {
        crate::git::run_with_env(root, args, &[], deadline, limits.max_git_output_bytes)
    };
    let (status, origins) = ask(&["config", "--list", "--show-origin", "--name-only", "-z"])?;
    if !status.success() {
        return Ok(None);
    }
    for origin in origins
        .split(|byte| *byte == 0)
        .filter_map(|record| record.strip_prefix(b"file:"))
    {
        let Ok(origin) = std::str::from_utf8(origin) else {
            return Ok(None);
        };
        let path = root.join(origin);
        if paths.last() != Some(&path) {
            paths.push(path);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".config")));
    paths.push("/etc/gitconfig".into());
    paths.extend(home.map(|home| home.join(".gitconfig")));
    paths.extend(user.iter().map(|user| user.join("git/config")));
    for name in ["git/ignore", "git/attributes"] {
        paths.extend(user.iter().map(|user| user.join(name)));
    }
    for name in ["core.excludesFile", "core.attributesFile"] {
        let (_, file) = ask(&["config", "--type=path", "-z", "--get", name])?;
        if let Some(file) = file.strip_suffix(b"\0").filter(|path| !path.is_empty()) {
            let Ok(file) = std::str::from_utf8(file) else {
                return Ok(None);
            };
            paths.push(root.join(file));
        }
    }
    let sparse = origins
        .split(|byte| *byte == 0)
        .any(|name| name == b"core.sparsecheckout");
    Ok(included(root, deadline, limits, paths)?.map(|()| sparse))
}

/// Where Git keeps what belongs to this checkout alone.
fn git_dir(identity: &crate::git::Identity) -> Option<PathBuf> {
    let dot_git = identity.root.join(".git");
    if dot_git.is_dir() {
        std::fs::canonicalize(&dot_git).ok()
    } else {
        let link = std::fs::read_to_string(&dot_git).ok()?;
        std::fs::canonicalize(
            identity
                .root
                .join(link.strip_prefix("gitdir:")?.trim_matches([' ', '\n'])),
        )
        .ok()
    }
}

/// Where Git keeps this checkout's HEAD, index and branches, and the object
/// store, without which it reads nothing. A branch that names another ref
/// moves when that one does, so it cannot be stamped.
pub(super) fn repository(
    identity: &crate::git::Identity,
    deadline: Instant,
) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let git_dir = git_dir(identity)?;
    paths.push(identity.root.join(".git"));
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    if head
        .strip_prefix("ref:")
        .is_some_and(|name| !name.trim().starts_with("refs/heads/"))
    {
        return None;
    }
    for name in [
        "HEAD",
        "index",
        "commondir",
        "info/sparse-checkout",
        "reftable/tables.list",
    ] {
        paths.push(git_dir.join(name));
    }
    let common = &identity.common_dir;
    for name in [
        "packed-refs",
        "objects/info",
        "reftable",
        "reftable/tables.list",
    ] {
        paths.push(common.join(name));
    }
    let mut waiting = vec![common.join("refs/heads")];
    while let Some(directory) = waiting.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            paths.push(directory);
            continue;
        };
        paths.push(directory);
        for entry in entries {
            if Instant::now() >= deadline {
                return None;
            }
            let entry = entry.ok()?;
            if entry.file_type().ok()?.is_dir() {
                waiting.push(entry.path());
            } else {
                let mut start = [0_u8; 4];
                let mut file = std::fs::File::from(
                    rustix::fs::open(
                        entry.path(),
                        rustix::fs::OFlags::RDONLY
                            | rustix::fs::OFlags::NONBLOCK
                            | rustix::fs::OFlags::CLOEXEC,
                        rustix::fs::Mode::empty(),
                    )
                    .ok()?,
                );
                std::io::Read::read_exact(&mut file, &mut start).ok()?;
                if start == *b"ref:" {
                    return None;
                }
                paths.push(entry.path());
            }
        }
    }
    Some(paths)
}

pub(super) fn of_repository(identity: &crate::git::Identity) -> Vec<PathBuf> {
    let common = &identity.common_dir;
    ["config", "info", "info/exclude", "info/attributes"]
        .iter()
        .map(|name| common.join(name))
        .chain([identity.root.join(".git")])
        .chain(git_dir(identity).map(|own| own.join("config.worktree")))
        .collect()
}
