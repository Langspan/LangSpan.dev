use super::{Registration, unix::now_ms};
use crate::{
    git::observer::{self, Snapshot},
    store::{StoreResult, VerifiedBaseline},
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) type ScanJob = (Registration, StoreResult<Option<Snapshot>>);

pub(super) struct ScanResult {
    pub(super) of: Registration,
    pub(super) snapshot: StoreResult<(Snapshot, VerifiedBaseline)>,
}

pub(super) fn run(jobs: mpsc::Receiver<ScanJob>, results: mpsc::SyncSender<ScanResult>) {
    for (of, previous) in jobs {
        let snapshot = previous.and_then(|previous| {
            let from = now_ms();
            let mut snapshot = observer::scan(&of.root, Instant::now() + Duration::from_secs(2))?;
            snapshot.scanned_from_ms = Some(from);
            let baseline = VerifiedBaseline::check(&of.root, previous, &snapshot)?;
            Ok((snapshot, baseline))
        });
        if results.send(ScanResult { of, snapshot }).is_err() {
            break;
        }
    }
}
