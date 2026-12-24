//! The coordinator's local endpoint, which only its owner reaches: the
//! owner-only Unix socket `daemon.sock` in the state directory. It refuses a
//! client of another user; `client` connects to it.

use std::{io, path::Path};

/// An accepted connection's reading half.
pub(super) type EndpointReader = tokio::net::unix::OwnedReadHalf;
/// An accepted connection's writing half.
pub(super) type EndpointWriter = tokio::net::unix::OwnedWriteHalf;

type Halves = (EndpointReader, EndpointWriter);

/// The bound endpoint.
pub(super) struct Listener {
    socket: tokio::net::UnixListener,
}

impl Listener {
    /// Binds the endpoint of `directory`, the canonical state directory,
    /// once the caller holds `daemon.lock`. Clients look only at
    /// `daemon.sock` and refuse one that is not owner-only. Binding creates
    /// the socket with the process umask, so it is bound under another
    /// name, made owner-only, then renamed into place: `daemon.sock` never
    /// exists with wider permissions, and once it exists it is listening
    /// (issue #205). The name is no longer than `daemon.sock`, so the state
    /// directory's length check covers it.
    pub(super) fn bind(directory: &Path) -> Result<Self, crate::Error> {
        use std::{fs, os::unix::fs::PermissionsExt};
        let socket = directory.join("daemon.sock");
        let binding = directory.join("daemon.bind");
        for path in [&socket, &binding] {
            remove_own_socket(path)?;
        }
        let listener = tokio::net::UnixListener::bind(&binding)
            .map_err(|e| format!("bind local Unix socket: {e}"))?;
        fs::set_permissions(&binding, fs::Permissions::from_mode(0o600))?;
        fs::rename(&binding, &socket)
            .map_err(|e| format!("move the local Unix socket into place: {e}"))?;
        Ok(Self { socket: listener })
    }

    /// The next connection, or `None` for one refused because its peer is
    /// not this user (logged as `peer_refused`).
    pub(super) async fn accept(&mut self) -> io::Result<Option<Halves>> {
        let (stream, _) = self.socket.accept().await?;
        Ok(crate::fs::local::peer_is_owner(&stream).then(|| stream.into_split()))
    }
}

/// Removes what a stopping coordinator leaves for clients to find in
/// `directory`: its socket.
pub(super) fn remove(directory: &Path) {
    let _ = remove_own_socket(&directory.join("daemon.sock"));
}

/// Remove a socket this user left at `path` from an earlier run. Anything
/// else there (a file, a link, another user's socket) is refused.
fn remove_own_socket(path: &Path) -> Result<(), crate::Error> {
    use std::{
        fs,
        os::unix::fs::{FileTypeExt, MetadataExt},
    };
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.file_type().is_socket()
                && metadata.uid() == rustix::process::geteuid().as_raw() =>
        {
            Ok(fs::remove_file(path)?)
        }
        Ok(_) => Err(format!(
            "refusing to replace a non-socket or foreign {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
        .into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
#[path = "../../tests/properties/core_endpoint.rs"]
mod core_properties;
