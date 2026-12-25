use super::{Registration, unix::now_ms};
use crate::{
    git::observer::{self, Look},
    store::{Previous, StoreResult, VerifiedBaseline},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

/// With the only files to look at, or none for all of them.
pub(super) type ScanJob = (Registration, (StoreResult<Previous>, Looked));

/// To look at `named` alone, if any, and to read `again` in any case.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Looked {
    pub(super) named: Vec<String>,
    pub(super) again: Vec<String>,
}

pub(super) struct Scanned {
    pub(super) snapshot: Arc<Look>,
    pub(super) checked: VerifiedBaseline,
    pub(super) whole: bool,
}

impl Scanned {
    pub(super) fn of(root: &Path, previous: Previous, snapshot: Arc<Look>) -> StoreResult<Self> {
        Ok(Self {
            checked: VerifiedBaseline::check(root, previous, &snapshot)?,
            snapshot,
            whole: true,
        })
    }
}

pub(super) struct ScanResult {
    pub(super) of: Registration,
    pub(super) snapshot: StoreResult<Scanned>,
    /// How long the scan itself took, without its wait for the state owner.
    pub(super) took: Duration,
}

struct Memos {
    kept: std::collections::HashMap<PathBuf, Kept>,
    aside: PathBuf,
    asked: Arc<Asked>,
}

struct Kept {
    memo: observer::memo::Memo,
    patience: Duration,
    /// Whether all was read once. Until then a look that runs out of time
    /// would only begin again.
    whole: bool,
    glance: Option<u64>,
    looked: Instant,
}

/// How often Git is asked about a checkout for what no glance shows, such as a
/// setting, or later: all of them share half a percent of a core for it.
const ASK_EVERY: Duration = Duration::from_secs(60);

const LONGEST_ASK: Duration = Duration::from_secs(30 * 60);

/// The untracked files Git last named in each checkout. No scan waits for it.
#[derive(Default)]
struct Asked(Mutex<BTreeMap<PathBuf, Answer>>);

struct Answer {
    told: Option<BTreeSet<String>>,
    due: Instant,
}

impl Asked {
    fn all(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Answer>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn next(&self) -> Option<(Instant, PathBuf)> {
        let all = self.all();
        let waits = all.iter().filter(|(_, answer)| answer.told.is_none());
        let due = waits.map(|(root, answer)| (answer.due, root));
        due.min().map(|(due, root)| (due, root.clone()))
    }

    fn ask(&self, root: &Path) -> Duration {
        let began = Instant::now();
        let told = observer::untracked(root, began + MOST_PATIENCE).ok();
        let took = began.elapsed();
        self.take(root, told, took);
        took
    }

    fn take(&self, root: &Path, told: Option<BTreeSet<String>>, took: Duration) {
        let mut all = self.all();
        let rest = took * 200 * all.len() as u32;
        if let Some(answer) = all.get_mut(root) {
            answer.told = told;
            answer.due = Instant::now() + rest.clamp(ASK_EVERY, LONGEST_ASK);
        }
    }

    fn pause(&self, took: Duration) -> Duration {
        let checkouts = self.all().len().max(1) as u32;
        let least = (ASK_EVERY / checkouts).max(took * 200).min(ASK_EVERY);
        let due = self.next().map(|(due, _)| due);
        let wait = due.map(|due| due.saturating_duration_since(Instant::now()));
        wait.unwrap_or(ASK_EVERY).clamp(least, ASK_EVERY)
    }

    fn keep_asking(&self, stop: &mpsc::Receiver<()>) {
        let mut pause = ASK_EVERY;
        while stop.recv_timeout(pause) == Err(mpsc::RecvTimeoutError::Timeout) {
            let next = self.next().filter(|(due, _)| *due <= Instant::now());
            let took = next.map(|(_, root)| self.ask(&root));
            pause = self.pause(took.unwrap_or_default());
        }
    }
}

/// So long after its last look a checkout is kept, the last of a repository on.
const KEEP: Duration = Duration::from_secs(10 * 60);

pub(super) const PATIENCE: Duration = Duration::from_secs(4);
pub(super) const MOST_PATIENCE: Duration = Duration::from_secs(32);
/// The longest one scan reads files: the next goes on, and another checkout
/// need not wait for all of a large one.
const SLICE: Duration = Duration::from_millis(500);

impl Memos {
    fn new(state: &Path) -> Self {
        Self {
            kept: Default::default(),
            aside: state.join("scanned-index"),
            asked: Default::default(),
        }
    }

    fn scan(&mut self, root: &Path) -> StoreResult<Arc<Look>> {
        self.kept.retain(|root, _| root.exists());
        let told = {
            let mut all = self.asked.all();
            all.retain(|root, _| self.kept.contains_key(root));
            let answer = all.entry(root.to_path_buf()).or_insert_with(|| Answer {
                told: None,
                due: Instant::now() + ASK_EVERY,
            });
            answer.told.take()
        };
        let kept = self.kept.remove(root);
        let new = || Kept::new(observer::memo::Memo::sliced(self.aside.clone(), SLICE));
        let mut kept = kept.unwrap_or_else(new);
        let others: Vec<_> = self.kept.values().map(|other| &other.memo).collect();
        let scanned = kept.scan(root, told, &others);
        self.kept.insert(root.to_path_buf(), kept);
        scanned
    }

    fn look(&mut self, root: &Path, asked: Looked) -> StoreResult<(Arc<Look>, bool)> {
        if let Some(mut kept) = self.kept.remove(root) {
            kept.memo.doubt(asked.again);
            let others: Vec<_> = self.kept.values().map(|other| &other.memo).collect();
            let look = kept.look_at(&asked.named, &others);
            self.kept.insert(root.to_path_buf(), kept);
            if let Some(look) = look {
                return Ok((look, false));
            }
        }
        Ok((self.scan(root)?, true))
    }

    fn leave(&mut self, now: Instant) {
        let mut last = BTreeMap::new();
        for kept in self.kept.values() {
            let at = last.entry(kept.memo.repository()).or_insert(kept.looked);
            *at = kept.looked.max(*at);
        }
        self.kept.retain(|_, kept| {
            now < kept.looked + KEEP || last.get(&kept.memo.repository()) == Some(&kept.looked)
        });
    }

    fn know(&mut self, root: &Path, last: &Look) {
        if !self.kept.contains_key(root) {
            let memo = observer::memo::Memo::sliced(self.aside.clone(), SLICE);
            let kept = Kept::new(memo.knowing(last.files.common()));
            self.kept.insert(root.to_path_buf(), kept);
        }
    }

    fn start_asking(&self) -> std::io::Result<mpsc::Sender<()>> {
        let (asked, (going, stop)) = (self.asked.clone(), mpsc::channel());
        let asker = std::thread::Builder::new().name("langspan-git-asker".into());
        asker.spawn(move || asked.keep_asking(&stop))?;
        Ok(going)
    }
}

impl Kept {
    fn new(memo: observer::memo::Memo) -> Self {
        Self {
            memo,
            patience: PATIENCE,
            whole: false,
            glance: None,
            looked: Instant::now(),
        }
    }

    fn look_at(&mut self, named: &[String], others: &[&observer::memo::Memo]) -> Option<Arc<Look>> {
        if named.is_empty() || self.glance.is_none() {
            return None;
        }
        self.looked = Instant::now();
        self.memo.begin(crate::store::wall_now_ms());
        let deadline = Instant::now() + self.patience;
        let look = observer::look_at(named, deadline, &mut self.memo, others);
        self.glance = self.glance.filter(|_| !self.memo.borrowed_young);
        look
    }

    fn scan(
        &mut self,
        root: &Path,
        told: Option<BTreeSet<String>>,
        others: &[&observer::memo::Memo],
    ) -> StoreResult<Arc<Look>> {
        self.looked = Instant::now();
        self.memo.begin(crate::store::wall_now_ms());
        let patience = if self.whole {
            self.patience
        } else {
            MOST_PATIENCE
        };
        let deadline = Instant::now() + patience;
        let glance = self.memo.glance();
        let moved = told.is_some_and(|told| !self.memo.knows(&told));
        let ask = moved || glance.is_none() || glance != self.glance;
        let scanned = observer::scan_with_memo(root, deadline, &mut self.memo, ask, others);
        let first = glance.is_none() && scanned.is_ok();
        let glance = glance.or_else(|| first.then(|| self.memo.glance_at_rest()).flatten());
        self.glance = glance.filter(|_| scanned.is_ok() && !self.memo.borrowed_young);
        if scanned.is_err() && Instant::now() >= deadline {
            self.patience = (self.patience * 2).min(MOST_PATIENCE);
        }
        let snapshot = scanned?;
        self.whole |= snapshot.coverage.omitted == 0;
        Ok(snapshot)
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
    loop {
        let (of, (previous, asked)) = match jobs.recv_timeout(ASK_EVERY) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                memos.leave(Instant::now());
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        memos.leave(Instant::now());
        let began = Instant::now();
        let snapshot = previous.and_then(|previous| {
            let previous = previous.loaded()?;
            if let Previous::Known { scan, .. } = &previous {
                memos.know(&of.root, scan);
            }
            let from = now_ms();
            let (snapshot, whole) = memos.look(&of.root, asked)?;
            let mut scanned = Scanned::of(&of.root, previous, snapshot)?;
            scanned.whole = whole;
            scanned.checked.scanned_from_ms = Some(from);
            Ok(scanned)
        });
        let took = began.elapsed();
        if results.send(ScanResult { of, snapshot, took }).is_err() {
            break;
        }
    }
}

#[cfg(test)]
#[path = "scan_worker_tests.rs"]
mod tests;
