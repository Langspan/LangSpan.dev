use super::{Failure, Index};
use crate::ids::registration::Registration;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone)]
pub(crate) struct SemanticIndex {
    pub(super) weight: usize,
    public: HashMap<String, Arc<HashSet<String>>>,
    of: Registration,
    versions: HashMap<String, Option<String>>,
    /// Files left out because they did not fit the budget: the version and
    /// what it weighs. One is read again when it changes or would fit.
    over: HashMap<String, (String, usize)>,
    uses: HashMap<String, Arc<FileUses>>,
}

#[derive(Clone, Default)]
pub(super) struct FileUses {
    pub(super) targets: Vec<String>,
    pub(super) modules: HashSet<String>,
    pub(super) root_items: HashSet<(String, String)>,
    pub(super) names: HashSet<String>,
}

impl SemanticIndex {
    /// Whether every current file is held, none left out for the budget.
    pub(super) fn complete(&self) -> bool {
        self.over.is_empty()
    }

    fn file_weight(&self, path: &str) -> usize {
        let text = |s: &String| s.len() + 64;
        let public = self
            .public
            .get(path)
            .map_or(0, |names| names.iter().map(text).sum());
        let uses = self.uses.get(path).map_or(0, |file| {
            file.names.iter().map(text).sum::<usize>()
                + file.targets.iter().map(text).sum::<usize>()
        });
        public + uses
    }
    pub(crate) fn known_public(&self, path: &str, name: &str) -> bool {
        self.public
            .get(path)
            .is_some_and(|names| names.contains(name))
    }

    pub(crate) fn public_symbol(&self, path: &str, name: &str, digest: &str) -> bool {
        self.versions.get(path).and_then(Option::as_deref) == Some(digest)
            && self.known_public(path, name)
    }

    pub(crate) fn direct_use(&self, module: &str, symbol: &str, requester: &str) -> bool {
        let Some(file) = self.uses.get(requester) else {
            return false;
        };
        self.versions.get(module).is_some_and(Option::is_some)
            && file.names.contains(symbol)
            && (file.modules.contains(module)
                || (self.known_public(module, symbol)
                    && file
                        .root_items
                        .iter()
                        .any(|(root, name)| root == module && name == symbol)))
    }

    fn resolve(&mut self, path: &str) {
        let Some(file) = self.uses.get_mut(path) else {
            return;
        };
        let file = Arc::make_mut(file);
        file.modules.clear();
        file.root_items.clear();
        let exists = |p: &str| self.versions.contains_key(p);
        for target in &file.targets {
            if let Some(module) = langspan_graph::resolve_direct_import(path, target, exists) {
                if module != path {
                    file.modules.insert(module);
                }
            } else if path.ends_with(".rs")
                && let Some(items) = target.strip_prefix("crate::")
                && let Some(root) = langspan_graph::resolve_direct_import(path, "crate::*", exists)
                && root != path
            {
                let alternate = if root.ends_with("lib.rs") {
                    "main.rs"
                } else {
                    "lib.rs"
                };
                let sibling = root.rsplit_once('/').map_or_else(
                    || alternate.to_owned(),
                    |(dir, _)| format!("{dir}/{alternate}"),
                );
                if exists(&sibling) && sibling != path {
                    continue;
                }
                let items = items
                    .strip_prefix('{')
                    .and_then(|group| group.strip_suffix('}'))
                    .unwrap_or(items);
                for name in items.split(',').map(str::trim) {
                    if !name.is_empty()
                        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                        && langspan_graph::resolve_direct_import(
                            path,
                            &format!("crate::{name}"),
                            exists,
                        )
                        .is_none()
                    {
                        file.root_items.insert((root.clone(), name.to_owned()));
                    }
                }
            }
        }
    }
}

impl Index {
    #[cfg(test)]
    pub(super) fn semantic_index(
        &mut self,
        of: &Registration,
    ) -> Result<Option<SemanticIndex>, Failure> {
        let mut facts = None;
        self.refresh_semantic_index(of, &mut facts)?;
        Ok(facts)
    }

    #[cfg(test)]
    pub(super) fn refresh_semantic_index(
        &mut self,
        of: &Registration,
        slot: &mut Option<SemanticIndex>,
    ) -> Result<(), Failure> {
        self.refresh_budgeted(of, slot, usize::MAX)
    }

    pub(super) fn refresh_budgeted(
        &mut self,
        of: &Registration,
        slot: &mut Option<SemanticIndex>,
        budget: usize,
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
        let mut versions = self.semantic_versions(ws)?;
        let mut facts = previous
            .filter(|index| &index.of == of)
            .unwrap_or_else(|| SemanticIndex {
                weight: 0,
                public: HashMap::new(),
                of: of.clone(),
                versions: HashMap::new(),
                over: HashMap::new(),
                uses: HashMap::new(),
            });
        let weight = facts.weight;
        facts.over.retain(|path, (digest, needs)| {
            let version = versions.get_mut(path);
            let same = version
                .as_ref()
                .is_some_and(|version| version.as_ref() == Some(digest));
            let keep = same && weight.saturating_add(*needs) > budget;
            if keep && let Some(version) = version {
                *version = None;
            }
            keep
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

        for path in &changed {
            facts.weight -= facts.file_weight(path);
            facts.public.remove(path);
            if facts.versions.get(path).is_some_and(Option::is_some) {
                let symbols = self.public_root_symbols(ws, path)?;
                if !symbols.is_empty() {
                    facts.public.insert(path.clone(), Arc::new(symbols));
                }
            }
            facts.uses.remove(path);
            if facts.versions.get(path).is_some_and(Option::is_some)
                && let Some(file) = self.file_uses(ws, path)?
            {
                facts.uses.insert(path.clone(), Arc::new(file));
            }
            let weight = facts.file_weight(path);
            if facts.weight.saturating_add(weight) > budget {
                facts.uses.remove(path);
                facts.public.remove(path);
                if let Some(Some(digest)) = facts.versions.insert(path.clone(), None) {
                    facts.over.insert(path.clone(), (digest, weight));
                }
            } else {
                facts.weight += weight;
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
