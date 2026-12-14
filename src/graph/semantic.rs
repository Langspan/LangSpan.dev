use super::{Failure, Index};
use crate::ids::registration::Registration;
use rusqlite::params;
use std::collections::{HashMap, HashSet};

pub struct SemanticIndex {
    of: Registration,
    versions: HashMap<String, Option<String>>,
    importers: HashMap<String, HashSet<String>>,
    uses: HashMap<String, FileUses>,
}

#[derive(Default)]
struct FileUses {
    targets: Vec<String>,
    modules: HashSet<String>,
    names: HashSet<String>,
}

impl SemanticIndex {
    pub fn direct_use(&self, module: &str, symbol: &str, requester: &str) -> bool {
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
    pub fn semantic_index(&mut self, of: &Registration) -> Result<Option<SemanticIndex>, Failure> {
        let mut facts = None;
        self.refresh_semantic_index(of, &mut facts)?;
        Ok(facts)
    }

    pub fn refresh_semantic_index(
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
        let built: bool = self.query_one(
            "SELECT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1 AND digest IS NOT NULL)
             OR (NOT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1)
                 AND EXISTS (SELECT 1 FROM passes WHERE workspace_id = ?1))",
            [ws],
            |row| row.get(0),
        )?;
        if !built {
            return Ok(());
        }
        let versions: HashMap<String, Option<String>> = self.query_all(
            "SELECT path, CASE WHEN digest = scan_digest AND partial = 0
             AND NOT EXISTS (SELECT 1 FROM unread u WHERE u.workspace_id = f.workspace_id
                             AND u.path = f.path) THEN digest END
             FROM files f WHERE workspace_id = ?1",
            [ws],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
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

    fn file_uses(&self, ws: &str, path: &str) -> Result<Option<FileUses>, Failure> {
        let targets: Vec<String> = self.query_all(
            "SELECT DISTINCT target FROM imports WHERE workspace_id = ?1 AND path = ?2",
            params![ws, path],
            |row| row.get(0),
        )?;
        if targets.is_empty() {
            return Ok(None);
        }
        let names = self.query_all(
            "SELECT callee FROM calls WHERE workspace_id = ?1 AND path = ?2
             UNION SELECT r.name FROM refs r WHERE r.workspace_id = ?1 AND r.path = ?2
             AND EXISTS (SELECT 1 FROM symbols s WHERE s.workspace_id = ?1 AND s.path = ?2
                 AND r.line BETWEEN s.line AND s.end_line AND NOT EXISTS (
                     SELECT 1 FROM imports i WHERE i.workspace_id = ?1 AND i.path = ?2
                     AND i.line BETWEEN s.line AND r.line))",
            params![ws, path],
            |r| r.get(0),
        )?;
        Ok(Some(FileUses {
            targets,
            names,
            modules: HashSet::new(),
        }))
    }
}
