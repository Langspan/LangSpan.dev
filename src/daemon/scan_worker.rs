use super::{Registration, unix::now_ms};
use crate::{
    git::observer::{self, Snapshot},
    graph::ScanView,
    store::{Previous, StoreResult, VerifiedBaseline},
};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(super) type ScanJob = (Registration, StoreResult<Previous>);

pub(super) struct Scanned {
    pub(super) snapshot: Arc<Snapshot>,
    pub(super) checked: VerifiedBaseline,
    pub(super) view: ScanView,
}

impl Scanned {
    pub(super) fn of(
        root: &std::path::Path,
        previous: Previous,
        snapshot: Arc<Snapshot>,
    ) -> StoreResult<Self> {
        Ok(Self {
            checked: VerifiedBaseline::check(root, previous, &snapshot)?,
            view: ScanView::of(&snapshot),
            snapshot,
        })
    }
}

pub(super) struct ScanResult {
    pub(super) of: Registration,
    pub(super) snapshot: StoreResult<Scanned>,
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
    fn scan(
        &mut self,
        state: &std::path::Path,
        root: &std::path::Path,
    ) -> StoreResult<Arc<Snapshot>> {
        self.0.retain(|_, kept| kept.used.elapsed() < MEMO_FOR);
        let kept = self.0.entry(root.to_path_buf()).or_insert_with(|| Kept {
            used: Instant::now(),
            memo: observer::memo::Memo::sliced(&state.join("git-index"), SLICE),
            patience: PATIENCE,
        });
        kept.used = Instant::now();
        kept.memo.begin(crate::store::wall_now_ms());
        let deadline = Instant::now() + kept.patience;
        let scanned = observer::scan_with_memo(root, deadline, &mut kept.memo);
        kept.patience = match scanned {
            Err(_) if Instant::now() >= deadline => (kept.patience * 2).min(MOST_PATIENCE),
            _ => PATIENCE,
        };
        Ok(scanned?)
    }
}

#[cfg(not(unix))]
#[derive(Default)]
struct Memos;

#[cfg(not(unix))]
impl Memos {
    fn scan(
        &mut self,
        state: &std::path::Path,
        root: &std::path::Path,
    ) -> StoreResult<Arc<Snapshot>> {
        Ok(Arc::new(observer::scan(root, Instant::now() + PATIENCE)?))
    }
}

pub(super) fn start(
    state: std::path::PathBuf,
    jobs: mpsc::Receiver<ScanJob>,
    results: mpsc::SyncSender<ScanResult>,
) -> std::io::Result<()> {
    let reader = std::thread::Builder::new().name("langspan-git-reader".into());
    reader.spawn(move || run(&state, jobs, results)).map(drop)
}

fn run(
    state: &std::path::Path,
    jobs: mpsc::Receiver<ScanJob>,
    results: mpsc::SyncSender<ScanResult>,
) {
    let mut memos = Memos::default();
    for (of, previous) in jobs {
        let began = Instant::now();
        let snapshot = previous.and_then(|previous| {
            let from = now_ms();
            let snapshot = memos.scan(state, &of.root)?;
            let mut scanned = Scanned::of(&of.root, previous, snapshot)?;
            scanned.checked.scanned_from_ms = Some(from);
            Ok(scanned)
        });
        let took = began.elapsed();
        if results.send(ScanResult { of, snapshot, took }).is_err() {
            break;
        }
    }
}
