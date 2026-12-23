use std::{
    fs, io,
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn configured(database: &Path, switch: &str, marker: &str) -> Option<PathBuf> {
    (crate::text::test_setting::var_os(switch).as_deref() == Some(std::ffi::OsStr::new("1")))
        .then(|| database.with_file_name(marker))
}

pub(crate) fn wait(path: &Path, limit: Duration) -> io::Result<()> {
    let gate = UnixDatagram::bind(path)?;
    let result = receive_release(&gate, limit);
    let removed = fs::remove_file(path);
    result.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("fixture gate {}: {error}", path.display()),
        )
    })?;
    removed
}

fn receive_release(gate: &UnixDatagram, limit: Duration) -> io::Result<()> {
    gate.set_read_timeout(Some(limit))?;
    let mut message = [0; 8];
    match gate.recv(&mut message) {
        Ok(7) if message.starts_with(b"release") => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a release message",
        )),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("no release within {limit:?}"),
            ))
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixture_without_a_release_names_its_expired_gate() {
        let path = std::env::temp_dir().join(format!("ls-gate-{}", std::process::id()));
        let error = wait(&path, Duration::from_millis(20)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(error.to_string().contains(&path.display().to_string()));
        assert!(!path.exists());
    }
}
