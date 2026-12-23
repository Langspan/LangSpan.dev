use super::{Index, semantic::SemanticIndex};
use crate::ids::registration::Registration;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const CACHE_BUDGET: usize = 128 * 1024 * 1024;
const ROOT_BUDGET: usize = 16 * 1024 * 1024;

struct Entry {
    of: Registration,
    epoch: Arc<()>,
    facts: Option<Arc<SemanticIndex>>,
    /// Whether `facts` came of the last refresh asked for.
    read: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SemanticCache(Arc<Mutex<HashMap<String, Entry>>>);

impl SemanticCache {
    pub(crate) fn snapshot(&self, of: &Registration) -> Option<Arc<SemanticIndex>> {
        let entries = lock(&self.0);
        let entry = entries.get(&of.workspace_id)?;
        (entry.of == *of).then(|| entry.facts.clone()).flatten()
    }

    pub(crate) fn forget(&self, id: &str) {
        let retired = lock(&self.0).remove(id);
        drop(retired);
    }
}

pub(crate) struct SemanticRefresh {
    pending: Arc<Mutex<VecDeque<Registration>>>,
    wake: mpsc::SyncSender<()>,
    cache: SemanticCache,
}

impl SemanticRefresh {
    pub(crate) fn start(path: PathBuf, cache: SemanticCache) -> std::io::Result<Self> {
        let pending = Arc::new(Mutex::new(VecDeque::<Registration>::new()));
        let (wake, receiver) = mpsc::sync_channel(1);
        let jobs = pending.clone();
        let published = cache.clone();
        std::thread::Builder::new()
            .name("langspan-semantic-reader".into())
            .spawn(move || {
                let mut reader = None;
                while receiver.recv().is_ok() {
                    loop {
                        let Some(of) = lock(&jobs).pop_front() else {
                            break;
                        };
                        let (epoch, previous, budget) = {
                            let entries = lock(&published.0);
                            let Some(entry) =
                                entries.get(&of.workspace_id).filter(|entry| entry.of == of)
                            else {
                                continue;
                            };
                            let others: usize = entries
                                .values()
                                .filter(|other| other.of.workspace_id != of.workspace_id)
                                .filter_map(|other| other.facts.as_ref())
                                .map(|facts| facts.weight)
                                .sum();
                            (
                                entry.epoch.clone(),
                                entry.facts.clone(),
                                ROOT_BUDGET.min(CACHE_BUDGET.saturating_sub(others)),
                            )
                        };
                        if reader.is_none() {
                            reader = Index::open_reader(&path).ok();
                        }
                        let Some(db) = reader.as_mut() else {
                            if let Some(entry) = lock(&published.0).get_mut(&of.workspace_id) {
                                entry.read = false;
                            }
                            continue;
                        };
                        let mut slot = previous.as_deref().cloned();
                        let read = db.refresh_budgeted(&of, &mut slot, budget).is_ok();
                        if !read {
                            reader = None;
                        }
                        let mut entries = lock(&published.0);
                        if let Some(entry) = entries.get_mut(&of.workspace_id)
                            && Arc::ptr_eq(&entry.epoch, &epoch)
                        {
                            entry.facts = slot.map(Arc::new);
                            entry.read = read;
                        }
                        drop(entries);
                        drop(previous);
                    }
                }
            })?;
        Ok(Self {
            pending,
            wake,
            cache,
        })
    }

    pub(crate) fn refresh(&self, of: &Registration) {
        {
            let mut entries = lock(&self.cache.0);
            if entries
                .get(&of.workspace_id)
                .is_none_or(|entry| entry.of != *of)
            {
                let old = entries.insert(
                    of.workspace_id.clone(),
                    Entry {
                        of: of.clone(),
                        epoch: Arc::new(()),
                        facts: None,
                        read: false,
                    },
                );
                drop(entries);
                drop(old);
            } else if let Some(entry) = entries.get_mut(&of.workspace_id) {
                entry.read = false;
            }
        }
        let mut pending = lock(&self.pending);
        if let Some(job) = pending
            .iter_mut()
            .find(|job| job.workspace_id == of.workspace_id)
        {
            *job = of.clone();
        } else {
            pending.push_back(of.clone());
        }
        let _ = self.wake.try_send(());
    }

    /// Queue a refresh unless the index did not change and the facts already
    /// held for this registration are complete.
    pub(crate) fn refresh_after(&self, of: &Registration, changed: bool) {
        let held = !changed
            && lock(&self.cache.0)
                .get(&of.workspace_id)
                .is_some_and(|entry| {
                    entry.of == *of
                        && entry.read
                        && entry.facts.as_ref().is_some_and(|facts| facts.complete())
                });
        if !held {
            self.refresh(of);
        }
    }

    pub(crate) fn imported(&self, of: &Registration) {
        self.cache.forget(&of.workspace_id);
        self.refresh(of);
    }

    pub(crate) fn prune(&self, live: &[String], forget: &[String]) {
        let keep = |id: &String| {
            if live.is_empty() {
                !forget.contains(id)
            } else {
                live.contains(id)
            }
        };
        lock(&self.pending).retain(|of| keep(&of.workspace_id));
        let mut entries = lock(&self.cache.0);
        let retired = entries.extract_if(|id, _| !keep(id)).collect::<Vec<_>>();
        drop(entries);
        drop(retired);
    }
}
