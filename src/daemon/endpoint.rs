use std::{io, path::Path};

pub(super) type EndpointReader = tokio::net::unix::OwnedReadHalf;
pub(super) type EndpointWriter = tokio::net::unix::OwnedWriteHalf;

type Halves = (EndpointReader, EndpointWriter);

pub(super) struct Listener {
    socket: tokio::net::UnixListener,
}

impl Listener {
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

    pub(super) async fn accept(&mut self) -> io::Result<Option<Halves>> {
        let (stream, _) = self.socket.accept().await?;
        Ok(crate::fs::local::peer_is_owner(&stream).then(|| stream.into_split()))
    }
}

pub(super) fn remove(directory: &Path) {
    let _ = remove_own_socket(&directory.join("daemon.sock"));
}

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
