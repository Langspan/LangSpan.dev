use super::{Failure, Index};
use crate::ids::registration::Registration;
use rusqlite::params;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct SemanticIndex {
    importers: HashMap<String, HashSet<String>>,
    names: HashMap<String, HashSet<String>>,
}

impl SemanticIndex {
    pub fn direct_use(&self, module: &str, symbol: &str, requester: &str) -> bool {
        self.importers
            .get(module)
            .is_some_and(|paths| paths.contains(requester))
            && self.names.get(requester).is_some_and(|names| names.contains(symbol))
    }
}

impl Index {
    pub fn semantic_index(&mut self, of: &Registration) -> Result<Option<SemanticIndex>, Failure> {
        let snapshot = self.connection.unchecked_transaction()?;
        let ws = &of.workspace_id;
        if !self.indexed_as(ws, &of.root, of.revision)? {
            return Ok(None);
        }
        let files: HashMap<String, bool> = self.query_all(
            "SELECT path, digest IS NOT NULL AND digest = scan_digest AND partial = 0
             AND NOT EXISTS (SELECT 1 FROM unread u WHERE u.workspace_id = f.workspace_id
                             AND u.path = f.path) FROM files f WHERE workspace_id = ?1",
            [ws],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if !files.values().any(|current| *current) {
            return Ok(None);
        }
        let mut facts = SemanticIndex::default();
        let mut imports = self.connection.prepare_cached(
            "SELECT DISTINCT path, target FROM imports WHERE workspace_id = ?1",
        )?;
        let mut rows = imports.query([ws])?;
        let mut requesters = HashSet::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            if files.get(&path) != Some(&true) {
                continue;
            }
            let target: String = row.get(1)?;
            if let Some(module) = langspan_graph::resolve_direct_import(&path, &target, |candidate| {
                files.contains_key(candidate)
            }) && path != module && files.get(&module) == Some(&true) {
                facts.importers.entry(module).or_default().insert(path.clone());
                requesters.insert(path);
            }
        }
        for path in requesters {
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
            facts.names.insert(path, names);
        }
        snapshot.commit()?;
        Ok(Some(facts))
    }
}
