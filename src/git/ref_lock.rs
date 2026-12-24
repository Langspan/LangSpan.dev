use super::GitError;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) enum FetchError {
    Git(GitError),
    Locked(RefLock),
}

impl From<GitError> for FetchError {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

pub(crate) struct RefLock {
    pub(crate) path: PathBuf,
    pub(crate) age: Duration,
    pub(crate) removed: bool,
}

impl RefLock {
    pub(crate) fn detail(&self) -> String {
        let action = if self.removed {
            "LangSpan removed the abandoned lock and will fetch again on the next pass."
        } else {
            "LangSpan will retry on the next pass. To clear it manually, first confirm that all Git operations using this repository have finished."
        };
        format!(
            "Git could not update its local tracking ref because {} was locked. {action}",
            self.path.display()
        )
    }
}

pub(crate) fn fetch(
    root: &Path,
    args: &[&str],
    remote: &str,
    deadline: Instant,
) -> Result<(), FetchError> {
    fetch_with_git_selection(root, args, remote, deadline, ["-c", "git"])
}

fn fetch_with_git_selection(
    root: &Path,
    args: &[&str],
    remote: &str,
    deadline: Instant,
    git_selection: [&str; 2],
) -> Result<(), FetchError> {
    let mut env = super::network_env(root, deadline)?;
    env.push(("LC_ALL", "C".as_ref()));
    let (status, _, errors) = super::run(root, args, &env, deadline, 64 * 1024)?;
    if status.success() {
        return Ok(());
    }
    if let Some(lock) = blocking_lock(root, remote, &errors, deadline, git_selection) {
        return Err(FetchError::Locked(lock));
    }
    let said = super::said(&errors);
    let detail = if said.is_empty() {
        String::new()
    } else {
        format!(" Git said: \"{said}\".")
    };
    Err(GitError::Failed(format!("could not fetch from Git remote {remote:?}; check that it is reachable and that you are signed in to it.{detail}")).into())
}

fn blocking_lock(
    root: &Path,
    remote: &str,
    errors: &[u8],
    deadline: Instant,
    git_selection: [&str; 2],
) -> Option<RefLock> {
    let diagnostic = String::from_utf8_lossy(errors);
    let (reference, reported) = diagnostic.lines().find_map(|line| {
        let (_, lock) = line
            .strip_prefix("error: ")?
            .split_once("cannot lock ref '")?;
        let (reference, path) = lock
            .strip_suffix("': File exists.")?
            .split_once("': Unable to create '")?;
        owned(reference, remote).then_some((reference, path))
    })?;
    let common = super::identity(root, deadline).ok()?.common_dir;
    let relative = PathBuf::from(format!("{reference}.lock"));
    let path = Path::new(&*super::plain(common.as_os_str())).join(&relative);
    if path != Path::new(reported) {
        return None;
    }
    let file = fs::symlink_metadata(&path).ok()?;
    let age = file.modified().ok()?.elapsed().unwrap_or_default();
    #[cfg(unix)]
    let removed = file.is_file()
        && age > Duration::from_secs(600)
        && local::remove_if_idle(&common, &relative, &file, deadline, git_selection);
    #[cfg(not(unix))]
    let removed = {
        let _ = git_selection;
        false
    };
    Some(RefLock { path, age, removed })
}

fn owned(reference: &str, remote: &str) -> bool {
    let Some(suffix) = reference
        .strip_prefix("refs/langspan/remote/")
        .or_else(|| reference.strip_prefix("refs/langspan/remote-branch/"))
    else {
        return false;
    };
    let Some((name, id)) = suffix.split_once('/') else {
        return false;
    };
    name == remote
        && !matches!(name, "" | "." | "..")
        && id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use local::local_filesystem;

#[cfg(unix)]
mod local {
    use super::*;
    use crate::process::bounded::{self, BoundedOutput, Capture, Environment};
    use rustix::fs::{AtFlags, Mode, OFlags, openat, statat, unlinkat};
    use std::{ffi::OsStr, fs::File, os::unix::fs::MetadataExt, path::Component};

    fn open_parent(common: &Path, relative: &Path) -> Option<File> {
        let mut dir = File::open(common).ok()?;
        for component in relative.parent()?.components() {
            let Component::Normal(name) = component else {
                return None;
            };
            dir = openat(
                &dir,
                name,
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .ok()?
            .into();
        }
        Some(dir)
    }

    pub(super) fn remove_if_idle(
        common: &Path,
        relative: &Path,
        file: &fs::Metadata,
        deadline: Instant,
        git_selection: [&str; 2],
    ) -> bool {
        let Some(dir) = open_parent(common, relative) else {
            return false;
        };
        let Some(name) = relative.file_name() else {
            return false;
        };
        if file.uid() != rustix::process::geteuid().as_raw()
            || file.nlink() != 1
            || !local_filesystem(&dir)
            || dir.try_lock().is_err()
            || !idle(&common.join(relative), deadline, git_selection)
        {
            return false;
        }
        let Ok(now) = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            return false;
        };
        i128::from(file.dev()) == i128::from(now.st_dev)
            && file.ino() == now.st_ino
            && file.ctime() == now.st_ctime
            && i128::from(file.ctime_nsec()) == i128::from(now.st_ctime_nsec)
            && unlinkat(&dir, name, AtFlags::empty()).is_ok()
    }

    #[cfg(target_os = "macos")]
    fn local_filesystem(dir: &File) -> bool {
        const MNT_LOCAL: u32 = 0x1000;
        rustix::fs::fstatfs(dir).is_ok_and(|stat| stat.f_flags & MNT_LOCAL != 0)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn local_filesystem(dir: &File) -> bool {
        const EXT: u32 = 0xef53;
        const XFS: u32 = 0x58465342;
        const BTRFS: u32 = 0x9123683e;
        const TMPFS: u32 = 0x01021994;
        rustix::fs::fstatfs(dir)
            .is_ok_and(|stat| matches!(stat.f_type as u32, EXT | XFS | BTRFS | TMPFS))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub(crate) fn local_filesystem(_: &File) -> bool {
        false
    }

    fn idle(path: &Path, deadline: Instant, [option, value]: [&str; 2]) -> bool {
        let lsof = if cfg!(target_os = "macos") {
            "/usr/sbin/lsof"
        } else {
            "/usr/bin/lsof"
        };
        let args: [&OsStr; 6] = [
            "-nP".as_ref(),
            "-Fp".as_ref(),
            option.as_ref(),
            value.as_ref(),
            "--".as_ref(),
            path.as_os_str(),
        ];
        let result = bounded::run_program(
            lsof,
            &args,
            Environment {
                clear: true,
                set: &[("LC_ALL", "C")],
            },
            deadline,
            Capture::Prefix(1),
            Capture::Prefix(1),
        );
        matches!(result, Ok(BoundedOutput::Exited {status, stdout, stderr})
            if status.code() == Some(1) && stdout.is_empty() && stderr.is_empty())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "../../tests/properties/core_ref_lock.rs"]
mod core_properties;
