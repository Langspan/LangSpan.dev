use super::{Failure, Index};
use crate::ids::registration::Registration;
use std::collections::{HashMap, HashSet};

pub(super) struct SemanticIndex {
    of: Registration,
    versions: HashMap<String, Option<String>>,
    importers: HashMap<String, HashSet<String>>,
    uses: HashMap<String, FileUses>,
}

#[derive(Default)]
pub(super) struct FileUses {
    pub(super) targets: Vec<String>,
    pub(super) modules: HashSet<String>,
    pub(super) names: HashSet<String>,
}

impl SemanticIndex {
    pub(super) fn direct_use(&self, module: &str, symbol: &str, requester: &str) -> bool {
        self.versions.get(module).is_some_and(Option::is_some)
            && self
                .importers
                .get(module)
                .is_some_and(|paths| paths.contains(requester))
            && self
                .uses
                .get(requester)
                .is_some_and(|file| file.names.contains(symbol))
    }

    fn unlink(&mut self, path: &str, modules: &HashSet<String>) {
        for module in modules {
            if let Some(paths) = self.importers.get_mut(module) {
                paths.remove(path);
                if paths.is_empty() {
                    self.importers.remove(module);
                }
            }
        }
    }

    fn resolve(&mut self, path: &str) {
        let Some(file) = self.uses.get_mut(path) else {
            return;
        };
        file.modules = file
            .targets
            .iter()
            .filter_map(|target| {
                langspan_graph::resolve_direct_import(path, target, |p| {
                    self.versions.contains_key(p)
                })
            })
            .filter(|module| module != path)
            .collect();
        for module in &file.modules {
            self.importers
                .entry(module.clone())
                .or_default()
                .insert(path.to_owned());
        }
    }
}

impl Index {
    pub(super) fn semantic_index(
        &mut self,
        of: &Registration,
    ) -> Result<Option<SemanticIndex>, Failure> {
        let mut facts = None;
        self.refresh_semantic_index(of, &mut facts)?;
        Ok(facts)
    }

    pub(super) fn refresh_semantic_index(
        &mut self,
        of: &Registration,
        slot: &mut Option<SemanticIndex>,
    ) -> Result<(), Failure> {
        let previous = slot.take();
        let snapshot = self.connection.unchecked_transaction()?;
        let ws = &of.workspace_id;
        if !self.indexed_as(ws, &of.root, of.revision)? {
            return Ok(());
        }
        if !self.semantic_built(ws)? {
            return Ok(());
        }
        let versions = self.semantic_versions(ws)?;
        let mut facts = previous
            .filter(|index| &index.of == of)
            .unwrap_or_else(|| SemanticIndex {
                of: of.clone(),
                versions: HashMap::new(),
                importers: HashMap::new(),
                uses: HashMap::new(),
            });
        let old = std::mem::replace(&mut facts.versions, versions);
        let topology_changed = old.len() != facts.versions.len()
            || old.keys().any(|p| !facts.versions.contains_key(p));
        let changed: Vec<String> = facts
            .versions
            .iter()
            .filter(|(p, v)| old.get(*p) != Some(*v))
            .map(|(p, _)| p.clone())
            .chain(
                old.keys()
                    .filter(|p| !facts.versions.contains_key(*p))
                    .cloned(),
            )
            .collect();
        if topology_changed {
            facts.importers.clear();
        }
        for path in &changed {
            if let Some(file) = facts.uses.remove(path)
                && !topology_changed
            {
                facts.unlink(path, &file.modules);
            }
            if facts.versions.get(path).is_some_and(Option::is_some)
                && let Some(file) = self.file_uses(ws, path)?
            {
                facts.uses.insert(path.clone(), file);
            }
        }
        snapshot.commit()?;
        let resolve = if topology_changed {
            facts.uses.keys().cloned().collect()
        } else {
            changed
        };
        for path in resolve {
            facts.resolve(&path);
        }
        *slot = Some(facts);
        Ok(())
    }
}
