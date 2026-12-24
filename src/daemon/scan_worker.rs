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
    asked: Instant,
    glance: Option<u64>,
}

#[cfg(unix)]
const MEMO_FOR: Duration = Duration::from_secs(60 * 60);
/// Git is asked after this long even when a glance shows nothing new.
#[cfg(unix)]
const ASK_EVERY: Duration = Duration::from_secs(60);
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
        let kept = self.0.entry(root.to_path_buf());
        let memo = || observer::memo::Memo::sliced(&state.join("git-index"), SLICE);
        kept.or_insert_with(|| Kept::new(memo())).scan(root)
    }
}

#[cfg(unix)]
impl Kept {
    fn new(memo: observer::memo::Memo) -> Self {
        Self {
            used: Instant::now(),
            memo,
            patience: PATIENCE,
            asked: Instant::now(),
            glance: None,
        }
    }

    fn scan(&mut self, root: &std::path::Path) -> StoreResult<Arc<Snapshot>> {
        self.used = Instant::now();
        self.memo.begin(crate::store::wall_now_ms());
        let deadline = Instant::now() + self.patience;
        let glance = self.memo.glance();
        let as_listed =
            glance.is_some() && glance == self.glance && self.asked.elapsed() < ASK_EVERY;
        if as_listed && let Some(last) = self.memo.settled() {
            return Ok(last);
        }
        let scanned = if as_listed {
            self.memo.go_on(deadline)
        } else {
            self.asked = Instant::now();
            observer::scan_with_memo(root, deadline, &mut self.memo)
        };
        self.glance = glance.filter(|_| scanned.is_ok());
        self.patience = match scanned {
            Err(_) if Instant::now() >= deadline => (self.patience * 2).min(MOST_PATIENCE),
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

#[cfg(all(test, unix))]
#[path = "scan_worker_tests.rs"]
mod tests;
