use super::bounded::OwnedChild;
use std::{ffi::OsString, fs::File, io, path::Path, process::Stdio};

pub(crate) struct DemoDaemon(OwnedChild);

impl DemoDaemon {
    pub(crate) fn start(
        executable: &Path,
        directory: &Path,
        state: &Path,
        environment: Vec<(OsString, OsString)>,
        log: File,
    ) -> io::Result<Self> {
        OwnedChild::start(executable, |command| {
            command
                .arg("daemon")
                .arg("--state-dir")
                .arg(state)
                .env_clear()
                .envs(environment)
                .current_dir(directory)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log);
        })
        .map(Self)
    }

    pub(crate) fn has_exited(&mut self) -> io::Result<bool> {
        self.0.has_exited()
    }

    pub(crate) fn cancel(&mut self) {
        self.0.cancel();
    }

    pub(crate) fn stop_and_reap(mut self) -> io::Result<()> {
        self.0.stop_and_reap().map(|_| ())
    }
}
