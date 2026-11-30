//! Owner-only filesystem primitives for the local transport.

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
fn check_owner(metadata: &fs::Metadata, directory: bool) -> Result<(), crate::Error> {
    if metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.permissions().mode() & 0o077 != 0
    {
        return Err("state files must belong to the current user and be owner-only (directory 0700, files 0600)".into());
    }
    if directory && !metadata.is_dir() || !directory && !metadata.is_file() {
        return Err("state path has an unexpected file type".into());
    }
    Ok(())
}

/// An owner-only directory, created if missing. A symlink, another owner or
/// a mode open to others is refused.
#[cfg(unix)]
pub(crate) fn private_directory(path: &Path) -> Result<(), crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => check_owner(&metadata, true)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path)?;
            check_owner(&fs::symlink_metadata(path)?, true)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Whether `path`, read without following a link, is an owner-only
/// directory of this user: the check `private_directory` makes, without
/// creating it.
pub(crate) fn check_private_directory(path: &Path) -> Result<(), crate::Error> {
    #[cfg(unix)]
    let opened = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let opened = langspan_windows::open_no_follow(path)?;
    check_owner(&opened, true)
}

#[cfg(any(unix, windows))]
pub(crate) fn prepare_directory(path: &Path) -> Result<PathBuf, crate::Error> {
    private_directory(path)?;
    let path = fs::canonicalize(path)?;
    check_socket_fits(&path)?;
    Ok(path)
}

/// Refuses a state directory whose `daemon.sock` would not fit in a Unix
/// socket address. `path` need not exist yet: its longest existing ancestor
/// is resolved first, as the daemon resolves the whole path once it exists
/// (on macOS `/var` becomes `/private/var`).
#[cfg(unix)]
pub(crate) fn check_socket_fits(path: &Path) -> Result<(), crate::Error> {
    let path = std::path::absolute(path)?;
    let mut existing = path.as_path();
    let mut rest = Vec::new();
    let resolved = loop {
        match fs::canonicalize(existing) {
            Ok(resolved) => break resolved,
            Err(_) => match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) => {
                    rest.push(name);
                    existing = parent;
                }
                _ => break existing.to_path_buf(),
            },
        }
    };
    let socket = rest
        .iter()
        .rev()
        .fold(resolved, |path, name| path.join(name))
        .join("daemon.sock");
    if socket.as_os_str().as_encoded_bytes().len() > 100 {
        return Err(format!(
            "state directory {} is too long for a Unix socket; choose a shorter --state-dir",
            path.display()
        )
        .into());
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn private_file(path: &Path, create: bool) -> Result<File, crate::Error> {
    let file = OpenOptions::new()
        .read(true)
        .write(create)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    check_owner(&file.metadata()?, false)?;
    Ok(file)
}

/// An owner-only file's bytes, at most `limit` of them; `None` when it does
/// not exist.
#[cfg(any(unix, windows))]
pub(crate) fn read_private(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, crate::Error> {
    use std::io::Read;
    let file = match private_file(path, false) {
        Ok(file) => file,
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(format!("{}: {error}", path.display()).into()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()).into());
    }
    Ok(Some(bytes))
}

/// Replaces `directory/name` whole with `bytes`, owner-only, so a reader
/// never sees half of it.
#[cfg(any(unix, windows))]
pub(crate) fn replace_private(
    directory: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), crate::Error> {
    private_directory(directory)?;
    Ok(replace_file(&directory.join(name), bytes, true)?)
}

/// Replaces `path` whole with `bytes`, owner-only, through a new file beside
/// it and a rename, so a reader never sees half of it. The new file's name is
/// `.NAME.tmp-PID`: a listing that matches an extension or skips dot files
/// never sees it. `sync` puts the bytes on disk before the rename.
#[cfg(any(unix, windows))]
pub(crate) fn replace_file(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    use std::io::Write;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let temporary = path.with_file_name(format!(
        ".{}.tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let _ = fs::remove_file(&temporary);
    // Closed before the rename, which Windows needs to replace a file.
    let written = new_private_file(&temporary)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            if sync { file.sync_all() } else { Ok(()) }
        })
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(any(unix, windows))]
pub(crate) fn check_existing_file(path: &Path) -> Result<(), crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            private_file(path, false)?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// A new owner-only file, opened to write without following a link; an
/// existing path is an error of kind `AlreadyExists`.
#[cfg(unix)]
pub(crate) fn new_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

/// One new owner-only directory; the parent must exist, and an existing path
/// is an error of kind `AlreadyExists`.
#[cfg(unix)]
pub(crate) fn new_private_directory(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

/// `path` and any missing parents, each created owner-only. One that exists
/// is accepted unchecked; `private_directory` checks its own path.
#[cfg(unix)]
pub(crate) fn private_directories(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Whether `metadata` is a regular file this user's shell could run: any
/// executable bit on Unix, any regular file on Windows, which has none.
#[cfg(unix)]
pub(crate) fn is_executable(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
}

#[cfg(windows)]
pub(crate) fn is_executable(metadata: &fs::Metadata) -> bool {
    metadata.is_file()
}

/// `path` opened for reading without waiting: on Unix a FIFO with no writer
/// cannot hold the open. Windows has no FIFO in the file system.
pub(crate) fn open_no_wait(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    options.open(path)
}

/// Owner-only on Windows, the counterpart of modes 0700 and 0600: owned by
/// this user, with a protected DACL that grants only this user and SYSTEM.
#[cfg(windows)]
fn check_owner(file: &File, directory: bool) -> Result<(), crate::Error> {
    if !langspan_windows::is_owner_only(file)? {
        return Err("state files must belong to the current user and be owner-only (an ACL that grants only this user and SYSTEM, with nothing inherited)".into());
    }
    let metadata = file.metadata()?;
    if directory && !metadata.is_dir() || !directory && !metadata.is_file() {
        return Err("state path has an unexpected file type".into());
    }
    Ok(())
}

/// An owner-only directory, created with any missing parents if missing. A
/// symbolic link or junction, another owner or an ACL open to others is
/// refused.
#[cfg(windows)]
pub(crate) fn private_directory(path: &Path) -> Result<(), crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => check_owner(&langspan_windows::open_no_follow(path)?, true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            private_directories(path)?;
            check_owner(&langspan_windows::open_no_follow(path)?, true)
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
pub(crate) fn private_directories(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        private_directories(parent)?;
    }
    match langspan_windows::create_private_directory(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        result => result,
    }
}

#[cfg(windows)]
pub(crate) fn new_private_directory(path: &Path) -> io::Result<()> {
    langspan_windows::create_private_directory(path)
}

/// The coordinator's Windows endpoint is a named pipe whose name does not
/// depend on the state directory's length, so every path fits.
#[cfg(windows)]
pub(crate) fn check_socket_fits(_path: &Path) -> Result<(), crate::Error> {
    Ok(())
}

#[cfg(windows)]
pub(crate) fn private_file(path: &Path, create: bool) -> Result<File, crate::Error> {
    let file = langspan_windows::open_private_file(path, create)?;
    check_owner(&file, false)?;
    Ok(file)
}

#[cfg(windows)]
pub(crate) fn new_private_file(path: &Path) -> io::Result<File> {
    langspan_windows::create_private_file(path)
}

#[cfg(unix)]
pub(crate) fn check_endpoint(state_dir: &Path) -> Result<(), crate::Error> {
    use std::os::unix::fs::FileTypeExt;
    let dir = fs::symlink_metadata(state_dir)?;
    check_owner(&dir, true)?;
    let socket = fs::symlink_metadata(state_dir.join("daemon.sock"))?;
    if !socket.file_type().is_socket()
        || socket.uid() != rustix::process::geteuid().as_raw()
        || socket.permissions().mode() & 0o077 != 0
    {
        return Err(
            "daemon socket must be an owner-only socket belonging to the current user".into(),
        );
    }
    Ok(())
}

/// On Windows the state directory must be owner-only; the coordinator's
/// pipe is checked as it is opened, since `connect_pipe` refuses a server of
/// another user.
#[cfg(windows)]
pub(crate) fn check_endpoint(state_dir: &Path) -> Result<(), crate::Error> {
    check_private_directory(state_dir)
}

/// The coordinator's named pipe for the state directory `state_dir`
/// (ADR 0055): named for this user and for the first 16 hex digits of the
/// SHA-256 of the canonical directory path, so every participant in one
/// coordination domain finds the same pipe.
#[cfg(windows)]
pub(crate) fn pipe_name(state_dir: &Path) -> Result<String, crate::Error> {
    let canonical = fs::canonicalize(state_dir)?;
    let digest = crate::sha256::digest(canonical.as_os_str().as_encoded_bytes());
    let hex = crate::sha256::hex(&digest);
    let short = hex.get(..16).unwrap_or_default();
    Ok(langspan_windows::pipe_name(short)?)
}

/// Whether the peer of an accepted connection is this process's user, as the
/// kernel reports it; a peer that is not, or whose user cannot be read, is
/// logged as `peer_refused`. Another user cannot reach the owner-only socket;
/// were the directory opened, this still holds (ADR 0039).
#[cfg(unix)]
pub(crate) fn peer_is_owner(stream: &tokio::net::UnixStream) -> bool {
    let peer = stream
        .peer_cred()
        .map_err(crate::Error::from)
        .and_then(|peer| check_peer(peer.uid()));
    if let Err(error) = &peer {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warn","event":"peer_refused","error":error.to_string()})
        );
    }
    peer.is_ok()
}

/// Refuses a socket peer whose effective user is not this process's: the
/// coordinator answers only its owner.
#[cfg(unix)]
fn check_peer(uid: u32) -> Result<(), crate::Error> {
    let owner = rustix::process::geteuid().as_raw();
    if uid != owner {
        return Err(format!(
            "refused a connection from user {uid}: the coordinator answers only its owner, user {owner}"
        )
        .into());
    }
    Ok(())
}

/// Real files and directories: owner-only is the operating system's
/// property (modes on Unix, ACLs on Windows), so only the file system shows
/// it. The same assertions hold on both.
#[cfg(test)]
mod owner_only {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            // Short: the state directory's socket must fit under it, and
            // macOS's per-user temporary directory is too long for that.
            #[cfg(unix)]
            let base = PathBuf::from("/tmp");
            #[cfg(not(unix))]
            let base = std::env::temp_dir();
            let path = base.join(format!(
                "ls-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .subsec_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What std creates is open to others whatever the umask: `mode` on
    /// Unix; on Windows, entries inherited from the parent.
    fn open_to_others(path: &Path, mode: u32) {
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    #[test]
    fn state_directories_are_created_owner_only_and_open_ones_refused() {
        let scratch = Scratch::new("directory");
        let state = scratch.0.join("a").join("state");
        private_directory(&state).unwrap();
        private_directory(&state).unwrap();
        assert!(prepare_directory(&state).unwrap().is_dir());

        let made = scratch.0.join("made").join("deeper");
        private_directories(&made).unwrap();
        private_directories(&made).unwrap();
        private_directory(&made).unwrap();

        let single = scratch.0.join("single");
        new_private_directory(&single).unwrap();
        private_directory(&single).unwrap();
        let again = new_private_directory(&single).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);

        let open = scratch.0.join("open");
        fs::create_dir(&open).unwrap();
        open_to_others(&open, 0o755);
        let error = private_directory(&open).unwrap_err();
        assert!(error.to_string().contains("owner-only"), "{error}");
    }

    #[test]
    fn state_files_are_created_owner_only_and_open_ones_refused() {
        let scratch = Scratch::new("file");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();
        let path = state.join("graph.db");
        check_existing_file(&path).unwrap();
        private_file(&path, true).unwrap();
        private_file(&path, false).unwrap();
        check_existing_file(&path).unwrap();
        assert!(
            private_file(&state, false).is_err(),
            "a directory is not a state file"
        );

        let marker = state.join("marker");
        new_private_file(&marker).unwrap();
        private_file(&marker, false).unwrap();
        let again = new_private_file(&marker).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);

        replace_private(&state, "areas.json", b"{\"a\":1}").unwrap();
        replace_private(&state, "areas.json", b"{}").unwrap();
        let read = read_private(&state.join("areas.json"), 16).unwrap();
        assert_eq!(read.as_deref(), Some(&b"{}"[..]));
        private_file(&state.join("areas.json"), false).unwrap();
        assert_eq!(read_private(&state.join("missing"), 16).unwrap(), None);

        let open = state.join("open.json");
        fs::write(&open, b"{}").unwrap();
        open_to_others(&open, 0o644);
        let error = private_file(&open, false).unwrap_err();
        assert!(error.to_string().contains("owner-only"), "{error}");
        assert!(check_existing_file(&open).is_err());
        assert!(read_private(&open, 16).is_err());

        assert!(!is_executable(&fs::metadata(&state).unwrap()));
        assert!(open_no_wait(&open).unwrap().metadata().unwrap().is_file());
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn a_file_is_executable_by_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("langspan-exec-{}", std::process::id()));
        std::fs::write(&path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let plain = super::is_executable(&std::fs::metadata(&path).unwrap());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o744)).unwrap();
        let runnable = super::is_executable(&std::fs::metadata(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!plain && runnable);
    }

    #[test]
    fn a_peer_of_another_user_is_refused() {
        let owner = rustix::process::geteuid().as_raw();
        assert!(super::check_peer(owner).is_ok());
        let error = super::check_peer(owner.wrapping_add(1)).unwrap_err();
        assert!(
            error.to_string().contains("answers only its owner"),
            "{error}"
        );
    }
}
