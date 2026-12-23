//! The coordinator's local endpoint, which only its owner reaches: the
//! owner-only Unix socket `daemon.sock` in the state directory, or on
//! Windows the owner-only named pipe named for that directory
//! (`local::pipe_name`, ADR 0055). Both refuse a client of another user;
//! `client` connects to either.

use std::{io, path::Path};

/// An accepted connection's reading half.
#[cfg(unix)]
pub(super) type EndpointReader = tokio::net::unix::OwnedReadHalf;
/// An accepted connection's writing half.
#[cfg(unix)]
pub(super) type EndpointWriter = tokio::net::unix::OwnedWriteHalf;
#[cfg(windows)]
type Pipe = tokio::net::windows::named_pipe::NamedPipeServer;
/// An accepted connection's reading half.
#[cfg(windows)]
pub(super) type EndpointReader = tokio::io::ReadHalf<Pipe>;
/// An accepted connection's writing half.
#[cfg(windows)]
pub(super) type EndpointWriter = tokio::io::WriteHalf<Pipe>;

type Halves = (EndpointReader, EndpointWriter);

/// The bound endpoint.
pub(super) struct Listener {
    #[cfg(unix)]
    socket: tokio::net::UnixListener,
    #[cfg(windows)]
    pipe: langspan_windows::PipeListener,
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
    #[cfg(unix)]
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

    /// Binds the endpoint of `directory`, the canonical state directory: the
    /// pipe's first instance, which fails if another process holds the name.
    #[cfg(windows)]
    pub(super) fn bind(directory: &Path) -> Result<Self, crate::Error> {
        let name = crate::fs::local::pipe_name(directory)?;
        let pipe = langspan_windows::PipeListener::bind(&name)
            .map_err(|e| format!("bind the coordinator's named pipe: {e}"))?;
        Ok(Self { pipe })
    }

    /// The next connection, or `None` for one refused because its peer is
    /// not this user (logged as `peer_refused`).
    #[cfg(unix)]
    pub(super) async fn accept(&mut self) -> io::Result<Option<Halves>> {
        let (stream, _) = self.socket.accept().await?;
        Ok(crate::fs::local::peer_is_owner(&stream).then(|| stream.into_split()))
    }

    /// The next connection, or `None` for one refused because its process is
    /// not this user's (logged as `peer_refused`), or one that failed before
    /// it was connected (logged as `accept_failed`): a client that leaves
    /// early must not stop the coordinator. The listener has a new instance
    /// waiting after either.
    #[cfg(windows)]
    pub(super) async fn accept(&mut self) -> io::Result<Option<Halves>> {
        use crate::process::bounded::wait_for_deadline_async;
        use tokio::time::Instant;

        /// A pause after a failed accept, so one that fails at once each
        /// time cannot spin.
        const AFTER_FAILURE: std::time::Duration = std::time::Duration::from_millis(50);
        match self.pipe.accept().await {
            Ok(pipe) => Ok(Some(tokio::io::split(pipe))),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                crate::text::log_line::log_json(
                    &serde_json::json!({"level":"warn","event":"peer_refused","error":error.to_string()}),
                );
                Ok(None)
            }
            Err(error) => {
                crate::text::log_line::log_json(
                    &serde_json::json!({"level":"warn","event":"accept_failed","error":error.to_string()}),
                );
                wait_for_deadline_async(Instant::now() + AFTER_FAILURE).await;
                Ok(None)
            }
        }
    }
}

/// Removes what a stopping coordinator leaves for clients to find in
/// `directory`: its socket on Unix. A named pipe ends with its process.
pub(super) fn remove(directory: &Path) {
    #[cfg(unix)]
    let _ = remove_own_socket(&directory.join("daemon.sock"));
    #[cfg(windows)]
    let _ = directory;
}

/// Remove a socket this user left at `path` from an earlier run. Anything
/// else there (a file, a link, another user's socket) is refused.
#[cfg(unix)]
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

#[cfg(all(test, unix))]
#[path = "../../tests/properties/core_endpoint.rs"]
mod core_properties;
