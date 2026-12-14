use super::{Index, semantic::SemanticIndex};
use crate::ids::registration::Registration;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

const CACHE_BUDGET: usize = 128 * 1024 * 1024;
const ROOT_BUDGET: usize = 16 * 1024 * 1024;

struct Entry {
    of: Registration,
    epoch: Arc<()>,
    facts: Option<Arc<SemanticIndex>>,
}

#[derive(Clone, Default)]
pub(crate) struct SemanticCache(Arc<Mutex<HashMap<String, Entry>>>);

impl SemanticCache {
    pub(crate) fn snapshot(&self, of: &Registration) -> Option<Arc<SemanticIndex>> {
        let entries = self.0.lock().unwrap();
        let entry = entries.get(&of.workspace_id)?;
        (entry.of == *of).then(|| entry.facts.clone()).flatten()
    }

    pub(crate) fn forget(&self, id: &str) {
        let retired = self.0.lock().unwrap().remove(id);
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
                        let Some(of) = jobs.lock().unwrap().pop_front() else {
                            break;
                        };
                        let (epoch, previous, budget) = {
                            let entries = published.0.lock().unwrap();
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
                        let Some(db) = reader.as_mut() else { continue };
                        let mut slot = previous.as_deref().cloned();
                        if db.refresh_budgeted(&of, &mut slot, budget).is_err() {
                            reader = None;
                        }
                        let mut entries = published.0.lock().unwrap();
                        if let Some(entry) = entries.get_mut(&of.workspace_id)
                            && Arc::ptr_eq(&entry.epoch, &epoch)
                        {
                            entry.facts = slot.map(Arc::new);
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
            let mut entries = self.cache.0.lock().unwrap();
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
                    },
                );
                drop(entries);
                drop(old);
            }
        }
        let mut pending = self.pending.lock().unwrap();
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
        self.pending
            .lock()
            .unwrap()
            .retain(|of| keep(&of.workspace_id));
        let mut entries = self.cache.0.lock().unwrap();
        let retired = entries.extract_if(|id, _| !keep(id)).collect::<Vec<_>>();
        drop(entries);
        drop(retired);
    }
}
