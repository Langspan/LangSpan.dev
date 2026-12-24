//! Owner-only filesystem primitives for the local transport.

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime},
};

#[cfg(any(unix, windows))]
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
fn is_owner_only(metadata: &fs::Metadata, directory: bool) -> bool {
    let forbidden = if directory { 0o077 } else { 0o177 };
    metadata.uid() == rustix::process::geteuid().as_raw()
        && metadata.permissions().mode() & forbidden == 0
}

#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct StatePermissions {
    pub(crate) owned_file_mode: Option<u32>,
}

#[cfg(unix)]
impl std::fmt::Display for StatePermissions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("state files must belong to the current user and be owner-only (directory 0700, files 0600)")
    }
}

#[cfg(unix)]
impl std::error::Error for StatePermissions {}

#[cfg(unix)]
fn check_owner(metadata: &fs::Metadata, directory: bool) -> Result<(), crate::Error> {
    if !is_owner_only(metadata, directory) {
        let owned_file =
            metadata.is_file() && metadata.uid() == rustix::process::geteuid().as_raw();
        return Err(StatePermissions {
            owned_file_mode: owned_file.then(|| metadata.mode() & 0o7777),
        }
        .into());
    }
    if directory && !metadata.is_dir() || !directory && !metadata.is_file() {
        return Err("state path has an unexpected file type".into());
    }
    Ok(())
}

/// An owner-only directory, created with any missing parents if missing.
/// A symlink (or junction on Windows), another owner or a mode/ACL open
/// to others is refused.
#[cfg(any(unix, windows))]
pub(crate) fn private_directory(path: &Path) -> Result<(), crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => private_directories(path)?,
        Err(error) => return Err(error.into()),
    }
    check_private_directory(path)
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
/// it and a rename, so a reader never sees half of it.
///
/// The temporary file is named `.NAME.tmp-PID-SEQ`, so listings that match an
/// extension or skip dot files ignore it and concurrent replacements in the
/// same process do not share a temporary path. Symbolic-link or non-directory
/// parents and symbolic-link or non-regular targets are refused. When `sync`
/// is true, this calls `File::sync_all` on the temporary file before the
/// rename and best-effort `File::sync_all` on the parent directory after the
/// rename on Unix (ignoring only `EINVAL` and `EROFS` from filesystems that
/// reject directory `fsync`; no-op on Windows). This relies on OS `sync_all`
/// semantics and does not guarantee hardware write-cache flushing or
/// parent-directory durability on Windows or Unix filesystems that reject
/// directory `fsync`.
#[cfg(any(unix, windows))]
pub(crate) fn replace_file(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    let sync = if sync { Sync::Disk } else { Sync::No };
    replace_file_inner(path, bytes, sync, None)
}

/// As `replace_file` with `sync`, but as durable as `state.sqlite3` is:
/// `fsync(2)`, without the flush of the disk's own cache that
/// `File::sync_all` adds on macOS, several milliseconds a call.
#[cfg(any(unix, windows))]
pub(crate) fn replace_file_as_store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file_inner(path, bytes, Sync::Store, None)
}

pub(crate) fn sync_as_store(path: &Path) -> io::Result<()> {
    Sync::Store.apply(&OpenOptions::new().write(true).open(path)?)
}

pub(crate) fn move_as_store(from: &Path, to: &Path) -> io::Result<()> {
    let parent = replacement_parent(to)?;
    sync_as_store(from)?;
    fs::rename(from, to)?;
    sync_parent_by(parent, Sync::Store)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sync {
    No,
    Store,
    Disk,
}

impl Sync {
    fn apply(self, file: &File) -> io::Result<()> {
        match self {
            Self::No => Ok(()),
            #[cfg(unix)]
            Self::Store => rustix::fs::fsync(file).map_err(Into::into),
            #[cfg(not(unix))]
            Self::Store => file.sync_all(),
            Self::Disk => file.sync_all(),
        }
    }
}

/// Replaces `path` whole with `bytes`, owner-only, setting the temporary
/// file's modification time to `modified` before calling `File::sync_all`,
/// renaming it into place, and running best-effort parent-directory sync as
/// in `replace_file`.
#[cfg(any(unix, windows))]
pub(crate) fn replace_file_with_modified(
    path: &Path,
    bytes: &[u8],
    modified: SystemTime,
) -> io::Result<()> {
    replace_file_inner(path, bytes, Sync::Disk, Some(modified))
}

#[cfg(any(unix, windows))]
fn replace_file_inner(
    path: &Path,
    bytes: &[u8],
    sync: Sync,
    modified: Option<SystemTime>,
) -> io::Result<()> {
    let parent = replacement_parent(path)?;
    let temporary = write_temporary(path, bytes, sync, modified)?;
    rename_or_cleanup(&temporary, path)?;
    if sync == Sync::No {
        return Ok(());
    }
    sync_parent_by(parent, sync)
}

pub(crate) struct PreparedFile {
    temporary: Option<PathBuf>,
    target: PathBuf,
}

impl Drop for PreparedFile {
    fn drop(&mut self) {
        if let Some(path) = &self.temporary {
            let _ = fs::remove_file(path);
        }
    }
}

impl PreparedFile {
    pub(crate) fn publish_once(self) -> io::Result<bool> {
        let temporary = self.temporary.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        match fs::hard_link(temporary, &self.target) {
            Ok(()) => {
                sync_parent_dir(replacement_parent(&self.target)?)?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn replacement_parent(path: &Path) -> io::Result<&Path> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent_meta = fs::symlink_metadata(parent)?;
    if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to write through a symbolic link or non-directory parent",
        ));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to replace a symbolic link",
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to replace a non-regular file",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(parent)
}

pub(crate) fn prepare_file(path: &Path, bytes: &[u8]) -> io::Result<PreparedFile> {
    replacement_parent(path)?;
    Ok(PreparedFile {
        temporary: Some(write_temporary(path, bytes, Sync::Disk, None)?),
        target: path.to_owned(),
    })
}

fn write_temporary(
    path: &Path,
    bytes: &[u8],
    sync: Sync,
    modified: Option<SystemTime>,
) -> io::Result<PathBuf> {
    use std::io::Write;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let (temporary, mut file) = create_temp_file(path, name)?;
    // Closed before the rename, which Windows needs to replace a file.
    let written = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        if let Some(time) = modified {
            file.set_modified(time)?;
        }
        sync.apply(&file)
    })();
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(temporary)
}

#[cfg(any(unix, windows))]
fn rename_or_cleanup(temporary: &Path, target: &Path) -> io::Result<()> {
    if let Err(error) = fs::rename(temporary, target) {
        let _ = fs::remove_file(temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn create_temp_file(path: &Path, name: &OsStr) -> io::Result<(PathBuf, File)> {
    let pid = std::process::id();
    let name = name.to_string_lossy();
    for _ in 0..64 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_file_name(format!(".{name}.tmp-{pid}-{seq}"));
        match new_private_file(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    ))
}

/// Returns whether `error` indicates a Unix filesystem that rejects `fsync` on
/// a directory descriptor (`InvalidInput` / `EINVAL` or `ReadOnlyFilesystem` /
/// `EROFS`). Other I/O errors propagate to the caller.
#[cfg(unix)]
fn is_unsupported_dir_sync_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::ReadOnlyFilesystem
    )
}

#[cfg(unix)]
fn classify_dir_sync_result(result: io::Result<()>) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        // POSIX fsync(2) returns EINVAL or EROFS when the filesystem does not
        // support syncing a directory descriptor.
        Err(error) if is_unsupported_dir_sync_error(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Calls `File::sync_all` on `parent` without following a symbolic link.
///
/// Ignores only `EINVAL` and `EROFS` from filesystems that reject directory
/// `fsync`; propagates all other open or sync errors.
#[cfg(unix)]
fn sync_parent_dir(parent: &Path) -> io::Result<()> {
    sync_parent_by(parent, Sync::Disk)
}

#[cfg(unix)]
fn sync_parent_by(parent: &Path, sync: Sync) -> io::Result<()> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::DIRECTORY).bits() as i32)
        .open(parent)?;
    classify_dir_sync_result(sync.apply(&dir))
}

/// No-op on Windows, where `File::sync_all` does not sync a directory handle;
/// parent-directory durability is not provided on Windows.
#[cfg(windows)]
fn sync_parent_dir(_parent: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(windows)]
fn sync_parent_by(_parent: &Path, _sync: Sync) -> io::Result<()> {
    Ok(())
}

#[cfg(any(unix, windows))]
pub(crate) fn check_existing_file(path: &Path) -> Result<(), crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => private_file(path, false).map(|_| ()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
pub(crate) fn open_to_append(path: &Path) -> Result<fs::File, crate::Error> {
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    check_owner(&file.metadata()?, false)?;
    Ok(file)
}

#[cfg(windows)]
pub(crate) fn open_to_append(path: &Path) -> Result<fs::File, crate::Error> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let _created = private_file(path, true)?;
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    check_owner(&file, false)?;
    Ok(file)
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
    check_private_directory(state_dir)?;
    let socket = fs::symlink_metadata(state_dir.join("daemon.sock"))?;
    if !socket.file_type().is_socket() || !is_owner_only(&socket, false) {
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
    let hex = crate::ids::sha256::hex(&crate::ids::sha256::digest(
        canonical.as_os_str().as_encoded_bytes(),
    ));
    Ok(langspan_windows::pipe_name(
        hex.get(..16).unwrap_or_default(),
    )?)
}

/// Minimum interval between `ENOTCONN` `peer_refused` warnings.
#[cfg(unix)]
const PEER_NOT_CONNECTED_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(unix)]
struct PeerClosedLog {
    last_logged: Option<Instant>,
    suppressed: u64,
}

#[cfg(unix)]
impl PeerClosedLog {
    const fn new() -> Self {
        Self {
            last_logged: None,
            suppressed: 0,
        }
    }

    fn record(&mut self, now: Instant, interval: std::time::Duration) -> Option<u64> {
        match self.last_logged {
            Some(last) if now.saturating_duration_since(last) < interval => {
                self.suppressed = self.suppressed.saturating_add(1);
                None
            }
            _ => {
                let count = self.suppressed.saturating_add(1);
                self.suppressed = 0;
                self.last_logged = Some(now);
                Some(count)
            }
        }
    }
}

#[cfg(unix)]
static PEER_CLOSED_LOG: std::sync::Mutex<PeerClosedLog> =
    std::sync::Mutex::new(PeerClosedLog::new());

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
        let not_connected = error
            .downcast_ref::<io::Error>()
            .is_some_and(|io_err| io_err.kind() == io::ErrorKind::NotConnected);
        if not_connected {
            let count = PEER_CLOSED_LOG
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record(Instant::now(), PEER_NOT_CONNECTED_INTERVAL);
            if let Some(count) = count {
                crate::text::log_line::log_json(&serde_json::json!({
                    "level": "warn",
                    "event": "peer_refused",
                    "error": error.to_string(),
                    "count": count,
                }));
            }
        } else {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"peer_refused","error":error.to_string()}),
            );
        }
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

    fn socket_safe_temp_dir(name: &str) -> PathBuf {
        let leaf = format!(
            "ls-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        );
        let candidate = std::env::temp_dir().join(&leaf);
        if check_socket_fits(&candidate.join("daemon.sock")).is_ok() {
            return candidate;
        }
        let fallback = PathBuf::from("/tmp").join(&leaf);
        assert!(check_socket_fits(&fallback.join("daemon.sock")).is_ok());
        fallback
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = socket_safe_temp_dir(name);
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
        assert_eq!(
            new_private_directory(&single).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );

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
        assert_eq!(
            new_private_file(&marker).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );

        replace_private(&state, "areas.json", b"{\"a\":1}").unwrap();
        replace_private(&state, "areas.json", b"{}").unwrap();
        assert_eq!(
            read_private(&state.join("areas.json"), 16)
                .unwrap()
                .as_deref(),
            Some(&b"{}"[..])
        );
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

    #[cfg(unix)]
    #[test]
    fn a_file_is_executable_by_its_mode() {
        let scratch = Scratch::new("exec");
        let path = scratch.0.join("script");
        fs::write(&path, b"#!/bin/sh\n").unwrap();
        open_to_others(&path, 0o644);
        assert!(!is_executable(&fs::metadata(&path).unwrap()));
        open_to_others(&path, 0o744);
        assert!(is_executable(&fs::metadata(&path).unwrap()));
    }

    #[cfg(unix)]
    #[test]
    fn a_peer_of_another_user_is_refused() {
        let owner = rustix::process::geteuid().as_raw();
        assert!(check_peer(owner).is_ok());
        let error = check_peer(owner.wrapping_add(1)).unwrap_err();
        assert!(
            error.to_string().contains("answers only its owner"),
            "{error}"
        );
    }

    fn tmp_entries(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn concurrent_replacements_never_collide_and_readers_never_see_partial_writes() {
        use std::sync::{
            Arc, Barrier,
            atomic::{AtomicBool, AtomicUsize},
        };

        let scratch = Scratch::new("concurrent");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();
        let target = state.join("state.json");

        let make_payload = |writer: usize, seq: usize| -> Vec<u8> {
            let tag = format!("w{writer:02}-s{seq:04}");
            let body = tag.repeat(400);
            format!("{{\"tag\":\"{tag}\",\"body\":\"{body}\"}}\n").into_bytes()
        };
        let is_complete = |bytes: &[u8]| -> bool {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return false;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
                return false;
            };
            let Some(tag) = value.get("tag").and_then(serde_json::Value::as_str) else {
                return false;
            };
            let Some(body) = value.get("body").and_then(serde_json::Value::as_str) else {
                return false;
            };
            !tag.is_empty() && body == tag.repeat(400)
        };

        replace_file(&target, &make_payload(0, 0), true).unwrap();

        let writers = 4;
        let readers = 2;
        let iterations = 30;
        let barrier = Arc::new(Barrier::new(writers + readers));
        let done = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(AtomicUsize::new(0));

        std::thread::scope(|scope| {
            let mut writer_handles = Vec::new();
            for writer in 0..writers {
                let target = target.clone();
                let barrier = Arc::clone(&barrier);
                writer_handles.push(scope.spawn(move || {
                    barrier.wait();
                    for seq in 1..=iterations {
                        let payload = make_payload(writer + 1, seq);
                        replace_file(&target, &payload, true)
                            .expect("concurrent replace_file must never collide");
                    }
                }));
            }

            let mut reader_handles = Vec::new();
            for _ in 0..readers {
                let target = target.clone();
                let barrier = Arc::clone(&barrier);
                let done = Arc::clone(&done);
                let reads = Arc::clone(&reads);
                reader_handles.push(scope.spawn(move || {
                    barrier.wait();
                    while !done.load(Ordering::Acquire) {
                        let bytes = read_private(&target, 64 * 1024)
                            .expect("read_private must succeed during replacement")
                            .expect("target file must remain present during replacement");
                        assert!(
                            is_complete(&bytes),
                            "reader observed partial or corrupt content ({} bytes)",
                            bytes.len()
                        );
                        reads.fetch_add(1, Ordering::Relaxed);
                    }
                }));
            }

            for handle in writer_handles {
                handle.join().unwrap();
            }
            done.store(true, Ordering::Release);
            for handle in reader_handles {
                handle.join().unwrap();
            }
        });

        assert!(
            reads.load(Ordering::Relaxed) > 0,
            "readers checked the file"
        );
        let final_bytes = read_private(&target, 64 * 1024).unwrap().unwrap();
        assert!(is_complete(&final_bytes));
        #[cfg(unix)]
        assert_eq!(
            fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            tmp_entries(&state).is_empty(),
            "leftover temp files: {:?}",
            tmp_entries(&state)
        );
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_refuses_symlinks_non_regular_targets_and_cleans_up_on_failure() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new("symlinks");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();

        let outside = scratch.0.join("outside.txt");
        fs::write(&outside, b"untouched").unwrap();
        let link_target = state.join("link.json");
        symlink(&outside, &link_target).unwrap();
        assert!(replace_file(&link_target, b"overwritten", true).is_err());
        assert!(replace_private(&state, "link.json", b"overwritten").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert!(
            fs::symlink_metadata(&link_target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(tmp_entries(&state).is_empty());

        let real_dir = scratch.0.join("real_dir");
        private_directory(&real_dir).unwrap();
        let link_dir = scratch.0.join("link_dir");
        symlink(&real_dir, &link_dir).unwrap();
        assert!(replace_file(&link_dir.join("entry.json"), b"data", true).is_err());
        assert!(replace_private(&link_dir, "entry.json", b"data").is_err());
        assert_eq!(fs::read_dir(&real_dir).unwrap().count(), 0);

        let subdir = state.join("subdir");
        private_directory(&subdir).unwrap();
        assert!(replace_file(&subdir, b"data", true).is_err());
        assert!(subdir.is_dir());
        assert!(tmp_entries(&state).is_empty());

        assert!(replace_file(&scratch.0.join("missing/file.json"), b"data", true).is_err());

        let target = state.join("config.json");
        replace_file(&target, b"{\"v\":1}", true).unwrap();
        replace_file(&target, b"{\"v\":2}", true).unwrap();
        assert_eq!(
            fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(tmp_entries(&state).is_empty());
    }

    #[test]
    fn replace_file_with_modified_preserves_mtime_and_skips_existing_temp_name() {
        let scratch = Scratch::new("mtime");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();
        let target = state.join("entry.json");

        let next_seq = TEMP_SEQ.load(Ordering::Relaxed);
        let pre_existing = state.join(format!(".entry.json.tmp-{}-{next_seq}", std::process::id()));
        assert!(
            pre_existing
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|ext| ext.starts_with("tmp-")),
            "temp filename must retain the tmp- extension prefix for spool cleanup"
        );
        fs::write(&pre_existing, b"occupied").unwrap();

        let past = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        replace_file_with_modified(&target, b"{\"kept\":true}", past).unwrap();

        assert_eq!(
            read_private(&target, 64).unwrap().as_deref(),
            Some(&b"{\"kept\":true}"[..])
        );
        assert_eq!(fs::metadata(&target).unwrap().modified().unwrap(), past);
        #[cfg(unix)]
        assert_eq!(
            fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::read(&pre_existing).unwrap(),
            b"occupied",
            "pre-existing temp file must not be unlinked"
        );
        fs::remove_file(&pre_existing).unwrap();
        assert!(tmp_entries(&state).is_empty());
    }

    #[test]
    fn rename_failure_unlinks_temp_file_and_leaves_existing_directory_untouched() {
        use std::io::Write;

        let scratch = Scratch::new("rename-fail");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();
        let target_dir = state.join("existing-dir");
        private_directory(&target_dir).unwrap();
        let sentinel = target_dir.join("keep");
        fs::write(&sentinel, b"stay").unwrap();

        let (temporary, mut file) =
            create_temp_file(&target_dir, OsStr::new("existing-dir")).unwrap();
        file.write_all(b"pending").unwrap();
        drop(file);
        assert!(temporary.exists());
        assert_eq!(tmp_entries(&state).len(), 1);

        let error = rename_or_cleanup(&temporary, &target_dir).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::NotFound);
        assert!(
            !temporary.exists(),
            "temporary file must be unlinked when rename fails"
        );
        assert!(tmp_entries(&state).is_empty());
        assert!(target_dir.is_dir());
        assert_eq!(fs::read(&sentinel).unwrap(), b"stay");

        assert!(replace_file(&target_dir, b"pending", true).is_err());
        assert!(tmp_entries(&state).is_empty());
        assert_eq!(fs::read(&sentinel).unwrap(), b"stay");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_as_durable_as_the_store_replaces_whole_and_refuses_the_same_targets() {
        let scratch = Scratch::new("as-store");
        let target = scratch.0.join("entry.json");
        replace_file_as_store(&target, b"one").unwrap();
        replace_file_as_store(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
        let link = scratch.0.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(replace_file_as_store(&link, b"three").is_err());
        assert!(replace_file_as_store(&scratch.0.join("missing/entry"), b"x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn sync_parent_dir_classifies_errors_and_refuses_invalid_parents() {
        use std::os::unix::fs::symlink;

        for error in [
            io::Error::from(io::ErrorKind::InvalidInput),
            io::Error::from(io::ErrorKind::ReadOnlyFilesystem),
            io::Error::from_raw_os_error(rustix::io::Errno::INVAL.raw_os_error()),
            io::Error::from_raw_os_error(rustix::io::Errno::ROFS.raw_os_error()),
        ] {
            assert!(
                is_unsupported_dir_sync_error(&error),
                "expected unsupported dir-sync error to be tolerated: {error:?}"
            );
            assert!(
                classify_dir_sync_result(Err(error)).is_ok(),
                "unsupported dir-sync error must be ignored"
            );
        }
        assert!(classify_dir_sync_result(Ok(())).is_ok());

        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::Interrupted,
            io::ErrorKind::Unsupported,
            io::ErrorKind::Other,
        ] {
            let error = io::Error::from(kind);
            assert!(
                !is_unsupported_dir_sync_error(&error),
                "real I/O error must not be treated as unsupported dir sync: {kind:?}"
            );
            let propagated = classify_dir_sync_result(Err(error)).unwrap_err();
            assert_eq!(propagated.kind(), kind);
        }
        let eio = io::Error::from_raw_os_error(rustix::io::Errno::IO.raw_os_error());
        assert!(!is_unsupported_dir_sync_error(&eio));
        assert_eq!(
            classify_dir_sync_result(Err(eio))
                .unwrap_err()
                .raw_os_error(),
            Some(rustix::io::Errno::IO.raw_os_error())
        );

        let scratch = Scratch::new("sync-dir");
        let real_dir = scratch.0.join("real");
        private_directory(&real_dir).unwrap();
        sync_parent_dir(&real_dir).unwrap();

        let link_dir = scratch.0.join("link");
        symlink(&real_dir, &link_dir).unwrap();
        assert!(
            sync_parent_dir(&link_dir).is_err(),
            "sync_parent_dir must refuse a symbolic-link parent"
        );

        let regular = real_dir.join("file.txt");
        fs::write(&regular, b"x").unwrap();
        assert!(
            sync_parent_dir(&regular).is_err(),
            "sync_parent_dir must refuse a non-directory path"
        );

        let missing = scratch.0.join("missing");
        let missing_err = sync_parent_dir(&missing).unwrap_err();
        assert_eq!(missing_err.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn s15_exhaustive_permission_bitmasks_and_symlink_rejection() {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;

        let scratch = Scratch::new("s15-masks");
        let state = scratch.0.join("state");
        private_directory(&state).unwrap();

        for bits in 0_u32..=0o077 {
            let mode = 0o700 | bits;
            fs::set_permissions(&state, fs::Permissions::from_mode(mode)).unwrap();
            let dir_check = check_private_directory(&state);
            let dir_prep = private_directory(&state);
            if bits == 0 {
                assert!(dir_check.is_ok(), "0700 state dir must be accepted");
                assert!(dir_prep.is_ok(), "0700 state dir must be accepted");
            } else {
                assert!(
                    dir_check.is_err(),
                    "state dir with mode {mode:04o} must be refused"
                );
                assert!(
                    dir_prep.is_err(),
                    "state dir with mode {mode:04o} must be refused"
                );
            }
        }
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();

        let file = state.join("state.sqlite3");
        private_file(&file, true).unwrap();
        for bits in 0_u32..=0o177 {
            let mode = 0o600 | bits;
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            let open_res = private_file(&file, false);
            let exist_res = check_existing_file(&file);
            let read_res = read_private(&file, 64);
            if bits == 0 {
                assert!(open_res.is_ok(), "0600 state file must be accepted");
                assert!(exist_res.is_ok(), "0600 state file must be accepted");
                assert!(read_res.is_ok(), "0600 state file must be accepted");
            } else {
                assert!(
                    open_res.is_err(),
                    "state file with mode {mode:04o} must be refused by private_file"
                );
                assert!(
                    exist_res.is_err(),
                    "state file with mode {mode:04o} must be refused by check_existing_file"
                );
                assert!(
                    read_res.is_err(),
                    "state file with mode {mode:04o} must be refused by read_private"
                );
            }
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();

        let sock_path = state.join("daemon.sock");
        let _listener = UnixListener::bind(&sock_path).unwrap();
        for bits in 0_u32..=0o177 {
            let mode = 0o600 | bits;
            fs::set_permissions(&sock_path, fs::Permissions::from_mode(mode)).unwrap();
            let res = check_endpoint(&state);
            if bits == 0 {
                assert!(res.is_ok(), "0600 daemon.sock must be accepted");
            } else {
                assert!(
                    res.is_err(),
                    "daemon.sock with mode {mode:04o} must be refused"
                );
            }
        }
        drop(_listener);
        fs::remove_file(&sock_path).unwrap();

        let link_dir = scratch.0.join("state-link");
        symlink(&state, &link_dir).unwrap();
        assert!(check_private_directory(&link_dir).is_err());
        assert!(private_directory(&link_dir).is_err());
        assert!(prepare_directory(&link_dir).is_err());

        let link_file = state.join("link.sqlite3");
        symlink(&file, &link_file).unwrap();
        assert!(private_file(&link_file, false).is_err());
        assert!(private_file(&link_file, true).is_err());
        assert!(check_existing_file(&link_file).is_err());
        assert!(read_private(&link_file, 64).is_err());

        let real_sock = scratch.0.join("real.sock");
        let _real_listener = UnixListener::bind(&real_sock).unwrap();
        fs::set_permissions(&real_sock, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real_sock, &sock_path).unwrap();
        assert!(check_endpoint(&state).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn peer_closed_log_summarizes_enotconn_once_per_interval() {
        let mut log = PeerClosedLog::new();
        let interval = std::time::Duration::from_secs(60);
        let start = Instant::now();
        assert_eq!(log.record(start, interval), Some(1));
        assert_eq!(
            log.record(start + std::time::Duration::from_secs(1), interval),
            None
        );
        assert_eq!(
            log.record(start + std::time::Duration::from_secs(30), interval),
            None
        );
        assert_eq!(log.record(start + interval, interval), Some(3));
        assert_eq!(
            log.record(
                start + interval + std::time::Duration::from_secs(10),
                interval
            ),
            None
        );
        assert_eq!(log.record(start + interval * 2, interval), Some(2));
    }
}
