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
    /// How long the scan itself took, without its wait for the state owner.
    pub(super) took: Duration,
}

/// What the last scan of each checkout read. A checkout not scanned for
/// `MEMO_FOR` was removed or retired.
#[derive(Default)]
struct Memos(std::collections::HashMap<std::path::PathBuf, (Instant, observer::memo::Memo)>);

const MEMO_FOR: Duration = Duration::from_secs(60 * 60);

impl Memos {
    fn scan(&mut self, root: &std::path::Path, deadline: Instant) -> StoreResult<Snapshot> {
        self.0.retain(|_, (used, _)| used.elapsed() < MEMO_FOR);
        let (used, memo) = self
            .0
            .entry(root.to_path_buf())
            .or_insert_with(|| (Instant::now(), observer::memo::Memo::default()));
        *used = Instant::now();
        memo.begin(crate::store::wall_now_ms());
        Ok(observer::scan_with_memo(
            root,
            deadline,
            observer::Limits::default(),
            memo,
        )?)
    }
}

pub(super) fn run(jobs: mpsc::Receiver<ScanJob>, results: mpsc::SyncSender<ScanResult>) {
    let mut memos = Memos::default();
    for (of, previous) in jobs {
        let began = Instant::now();
        let snapshot = previous.and_then(|previous| {
            let from = now_ms();
            let mut snapshot = memos.scan(&of.root, Instant::now() + Duration::from_secs(2))?;
            snapshot.scanned_from_ms = Some(from);
            let baseline = VerifiedBaseline::check(&of.root, previous, &snapshot)?;
            Ok((snapshot, baseline))
        });
        let took = began.elapsed();
        if results.send(ScanResult { of, snapshot, took }).is_err() {
            break;
        }
    }
}
