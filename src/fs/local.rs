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

/// Whether `metadata`, read without following a link, is an owner-only
/// directory of this user: the check `private_directory` makes.
#[cfg(unix)]
pub(crate) fn check_private_directory(metadata: &fs::Metadata) -> Result<(), crate::Error> {
    check_owner(metadata, true)
}

#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
pub(crate) fn replace_private(
    directory: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), crate::Error> {
    use std::io::Write;
    private_directory(directory)?;
    let temporary = directory.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| -> Result<(), crate::Error> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, directory.join(name))?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(unix)]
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

#[cfg(all(test, unix))]
mod tests {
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
