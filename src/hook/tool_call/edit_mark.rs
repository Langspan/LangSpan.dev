use super::{Config, Identities, Reply, file_state};
use crate::shell::{PreparedEdit, prepare_edit};
use langspan_core::FileState;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::Instant,
};

type Mark = Result<PreparedEdit, crate::Error>;

pub(super) struct EditStart(std::io::Result<Receiver<Mark>>);

pub(super) fn versions(root: &Path, paths: &[String]) -> BTreeMap<String, Option<FileState>> {
    paths
        .iter()
        .map(|path| (path.clone(), file_state(root, path)))
        .collect()
}

impl EditStart {
    pub(super) fn prepare(config: &Config, ids: &Identities, paths: &[String]) -> Self {
        let before = versions(&config.root, paths);
        let state = config.state_dir.clone();
        let root = config.root.clone();
        let operation = ids.operation_id.clone();
        let session = ids.session_id.clone();
        let (send, ready) = mpsc::channel();
        let worker = std::thread::Builder::new().spawn(move || {
            let _ = send.send(prepare_edit(&state, &operation, &session, &root, before));
        });
        Self(worker.map(|_| ready))
    }

    pub(super) fn ready(self, by: Instant) -> Result<Mark, Reply> {
        match self.0 {
            Ok(receiver) => receiver
                .recv_timeout(by.saturating_duration_since(Instant::now()))
                .map_err(|error| match error {
                    RecvTimeoutError::Timeout => Reply::none(
                        "timeout",
                        "edit mark preparation missed the coordination deadline",
                    ),
                    RecvTimeoutError::Disconnected => {
                        Reply::none("unavailable", "edit mark worker stopped before admission")
                    }
                }),
            Err(error) => Ok(Err(error.into())),
        }
    }
}
