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
#[cfg(unix)]
#[derive(Default)]
struct Memos(std::collections::HashMap<std::path::PathBuf, Kept>);

#[cfg(unix)]
struct Kept {
    used: Instant,
    memo: observer::memo::Memo,
    /// How long a scan may take. It doubles while Git needs longer for one
    /// answer, on a busy machine or in a very large repository.
    patience: Duration,
}

#[cfg(unix)]
const MEMO_FOR: Duration = Duration::from_secs(60 * 60);
const PATIENCE: Duration = Duration::from_secs(4);
#[cfg(unix)]
const MOST_PATIENCE: Duration = Duration::from_secs(32);
/// The longest one scan reads files: the next goes on, and another checkout
/// need not wait for all of a large one.
#[cfg(unix)]
const SLICE: Duration = Duration::from_millis(500);

#[cfg(unix)]
impl Memos {
    fn scan(&mut self, root: &std::path::Path) -> StoreResult<Snapshot> {
        self.0.retain(|_, kept| kept.used.elapsed() < MEMO_FOR);
        let kept = self.0.entry(root.to_path_buf()).or_insert_with(|| Kept {
            used: Instant::now(),
            memo: observer::memo::Memo::sliced(SLICE),
            patience: PATIENCE,
        });
        kept.used = Instant::now();
        kept.memo.begin(crate::store::wall_now_ms());
        let limits = observer::Limits::default();
        let deadline = Instant::now() + kept.patience;
        let scanned = observer::scan_with_memo(root, deadline, limits, &mut kept.memo);
        kept.patience = match scanned {
            Err(_) if Instant::now() >= deadline => (kept.patience * 2).min(MOST_PATIENCE),
            _ => PATIENCE,
        };
        Ok(std::sync::Arc::unwrap_or_clone(scanned?))
    }
}

#[cfg(not(unix))]
#[derive(Default)]
struct Memos;

#[cfg(not(unix))]
impl Memos {
    fn scan(&mut self, root: &std::path::Path) -> StoreResult<Snapshot> {
        Ok(observer::scan(root, Instant::now() + PATIENCE)?)
    }
}

pub(super) fn run(jobs: mpsc::Receiver<ScanJob>, results: mpsc::SyncSender<ScanResult>) {
    let mut memos = Memos::default();
    for (of, previous) in jobs {
        let began = Instant::now();
        let snapshot = previous.and_then(|previous| {
            let from = now_ms();
            let mut snapshot = memos.scan(&of.root)?;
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
