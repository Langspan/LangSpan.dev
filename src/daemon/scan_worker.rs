use super::{Registration, unix::now_ms};
use crate::{
    git::observer::{self, Snapshot},
    graph::ScanView,
    store::{Previous, StoreResult, VerifiedBaseline},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc},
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
struct Memos {
    kept: std::collections::HashMap<PathBuf, Kept>,
    aside: PathBuf,
    asked: Arc<Asked>,
}

#[cfg(unix)]
struct Kept {
    used: Instant,
    memo: observer::memo::Memo,
    patience: Duration,
    glance: Option<u64>,
}

#[cfg(unix)]
const MEMO_FOR: Duration = Duration::from_secs(60 * 60);
/// How often Git is asked about a checkout for what no glance shows, such as a
/// setting, or later: all of them share half a percent of a core for it.
#[cfg(unix)]
const ASK_EVERY: Duration = Duration::from_secs(60);

/// The untracked files Git last named in each checkout. It is asked beside the
/// scans, which never wait for it, and look closer where they know others.
#[cfg(unix)]
#[derive(Default)]
struct Asked(Mutex<BTreeMap<PathBuf, Option<BTreeSet<String>>>>);

#[cfg(unix)]
impl Asked {
    fn all(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Option<BTreeSet<String>>>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ask_next(&self, last: &mut Option<PathBuf>) {
        use std::ops::Bound::{Excluded, Unbounded};
        let next = {
            let all = self.all();
            let after = last
                .iter()
                .flat_map(|last| all.range::<PathBuf, _>((Excluded(last), Unbounded)));
            after.chain(all.iter()).next().map(|(root, _)| root.clone())
        };
        let Some(root) = next else { return };
        let told = observer::untracked(&root, Instant::now() + MOST_PATIENCE).ok();
        if let Some(answer) = self.all().get_mut(&root) {
            *answer = told;
        }
        *last = Some(root);
    }

    fn keep_asking(&self, stop: &mpsc::Receiver<()>) {
        let (mut last, mut pause) = (None, ASK_EVERY);
        while stop.recv_timeout(pause) == Err(mpsc::RecvTimeoutError::Timeout) {
            let checkouts = self.all().len().max(1) as u32;
            let began = Instant::now();
            self.ask_next(&mut last);
            pause = (ASK_EVERY / checkouts).max(began.elapsed() * 200);
        }
    }
}
const PATIENCE: Duration = Duration::from_secs(4);
#[cfg(unix)]
const MOST_PATIENCE: Duration = Duration::from_secs(32);
/// The longest one scan reads files: the next goes on, and another checkout
/// need not wait for all of a large one.
#[cfg(unix)]
const SLICE: Duration = Duration::from_millis(500);

#[cfg(unix)]
impl Memos {
    fn new(state: &std::path::Path) -> Self {
        Self {
            kept: Default::default(),
            aside: state.join("scanned-index"),
            asked: Default::default(),
        }
    }

    fn scan(&mut self, root: &std::path::Path) -> StoreResult<Arc<Snapshot>> {
        self.kept.retain(|_, kept| kept.used.elapsed() < MEMO_FOR);
        let told = {
            let mut all = self.asked.all();
            all.retain(|root, _| self.kept.contains_key(root));
            all.entry(root.to_path_buf()).or_default().take()
        };
        let kept = self.kept.entry(root.to_path_buf());
        kept.or_insert_with(|| Kept::new(observer::memo::Memo::sliced(self.aside.clone(), SLICE)))
            .scan(root, told)
    }

    fn start_asking(&self) -> std::io::Result<mpsc::Sender<()>> {
        let (asked, (going, stop)) = (self.asked.clone(), mpsc::channel());
        let asker = std::thread::Builder::new().name("langspan-git-asker".into());
        asker.spawn(move || asked.keep_asking(&stop))?;
        Ok(going)
    }
}

#[cfg(unix)]
impl Kept {
    fn new(memo: observer::memo::Memo) -> Self {
        Self {
            used: Instant::now(),
            memo,
            patience: PATIENCE,
            glance: None,
        }
    }

    /// `told`: the untracked files, where Git was asked since the last scan.
    fn scan(
        &mut self,
        root: &std::path::Path,
        told: Option<BTreeSet<String>>,
    ) -> StoreResult<Arc<Snapshot>> {
        self.used = Instant::now();
        self.memo.begin(crate::store::wall_now_ms(), told.is_some());
        let deadline = Instant::now() + self.patience;
        let glance = self.memo.glance();
        let others = told.is_some_and(|told| !self.memo.knows(&told));
        let ask = others || glance.is_none() || glance != self.glance;
        let scanned = observer::scan_with_memo(root, deadline, &mut self.memo, ask);
        self.glance = glance.filter(|_| scanned.is_ok());
        self.patience = match scanned {
            Err(_) if Instant::now() >= deadline => (self.patience * 2).min(MOST_PATIENCE),
            _ => PATIENCE,
        };
        Ok(scanned?)
    }
}

#[cfg(not(unix))]
struct Memos;

#[cfg(not(unix))]
impl Memos {
    fn new(_state: &std::path::Path) -> Self {
        Self
    }

    fn start_asking(&self) -> std::io::Result<mpsc::Sender<()>> {
        Ok(mpsc::channel().0)
    }

    fn scan(&mut self, root: &std::path::Path) -> StoreResult<Arc<Snapshot>> {
        Ok(Arc::new(observer::scan(root, Instant::now() + PATIENCE)?))
    }
}

pub(super) fn start(
    state: PathBuf,
    jobs: mpsc::Receiver<ScanJob>,
    results: mpsc::SyncSender<ScanResult>,
) -> std::io::Result<()> {
    let memos = Memos::new(&state);
    let asking = memos.start_asking()?;
    let reader = std::thread::Builder::new().name("langspan-git-reader".into());
    let read = move || {
        run(memos, jobs, results);
        drop(asking);
    };
    reader.spawn(read).map(drop)
}

fn run(mut memos: Memos, jobs: mpsc::Receiver<ScanJob>, results: mpsc::SyncSender<ScanResult>) {
    for (of, previous) in jobs {
        let began = Instant::now();
        let snapshot = previous.and_then(|previous| {
            let from = now_ms();
            let snapshot = memos.scan(&of.root)?;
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
