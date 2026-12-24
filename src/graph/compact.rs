//! Keeping the index file as small as the checkouts it serves need.
//!
//! The index is derived and rebuildable, so `retain` drops rows for removed
//! workspaces and compacts the file when freed pages reach a fifth of it.

use super::{Failure, Index, write::WORKSPACE_TABLES};
use rusqlite::params_from_iter;

/// Compact when at least this share of the file's pages (a fifth) is free.
const FREE_SHARE: i64 = 5;

impl Index {
    /// Forget every workspace not in `live`, then compact the file when much
    /// of it is free. Without `live` entries nothing is forgotten, so a caller
    /// that could not list registered workspaces cannot empty the index.
    /// Returns how many workspaces were forgotten.
    pub(crate) fn retain(&mut self, live: &[String]) -> Result<u32, Failure> {
        let mut forgotten = 0u32;
        if !live.is_empty() {
            let tx = self.connection.transaction()?;
            let marks = vec!["?"; live.len()].join(",");
            let gone: Vec<String> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT workspace_id FROM roots WHERE workspace_id NOT IN ({marks})
                     UNION SELECT workspace_id FROM files WHERE workspace_id NOT IN ({marks})
                     UNION SELECT workspace_id FROM passes WHERE workspace_id NOT IN ({marks})"
                ))?;
                stmt.query_map(params_from_iter(live.iter().chain(live).chain(live)), |r| {
                    r.get(0)
                })?
                .collect::<Result<_, _>>()?
            };
            delete_workspaces(&tx, &gone)?;
            tx.commit()?;
            self.settled.retain(|id, _| !gone.contains(id));
            forgotten = u32::try_from(gone.len()).unwrap_or(u32::MAX);
        }
        self.compact_pages()?;
        Ok(forgotten)
    }

    /// Keeps what is known of the workspace, and claims none of it as current
    /// until its next scan, as `Index::open` does for all.
    pub(crate) fn unlook(&mut self, workspace_id: &str) -> Result<(), Failure> {
        self.settled.remove(workspace_id);
        self.watched.remove(workspace_id);
        self.connection.execute(
            "DELETE FROM scan_summary WHERE workspace_id = ?1",
            [workspace_id],
        )?;
        Ok(())
    }

    pub(crate) fn forget(&mut self, workspaces: &[String]) -> Result<u32, Failure> {
        let mut forgotten = 0u32;
        if !workspaces.is_empty() {
            let tx = self.connection.transaction()?;
            let marks = vec!["?"; workspaces.len()].join(",");
            let gone: Vec<String> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT workspace_id FROM roots WHERE workspace_id IN ({marks})
                     UNION SELECT workspace_id FROM files WHERE workspace_id IN ({marks})
                     UNION SELECT workspace_id FROM passes WHERE workspace_id IN ({marks})"
                ))?;
                stmt.query_map(
                    params_from_iter(workspaces.iter().chain(workspaces).chain(workspaces)),
                    |r| r.get(0),
                )?
                .collect::<Result<_, _>>()?
            };
            delete_workspaces(&tx, &gone)?;
            tx.commit()?;
            self.settled.retain(|id, _| !gone.contains(id));
            forgotten = u32::try_from(gone.len()).unwrap_or(u32::MAX);
        }
        self.compact_pages()?;
        Ok(forgotten)
    }

    fn compact_pages(&mut self) -> Result<(), Failure> {
        let pages: i64 = self
            .connection
            .pragma_query_value(None, "page_count", |r| r.get(0))?;
        let free: i64 = self
            .connection
            .pragma_query_value(None, "freelist_count", |r| r.get(0))?;
        if free > 0 && free * FREE_SHARE >= pages {
            self.connection.execute_batch("VACUUM")?;
        }
        self.checkpoint()
    }

    fn checkpoint(&mut self) -> Result<(), Failure> {
        self.checkpoint_pending = true;
        self.log_held = false;
        let (busy, log, checkpointed): (bool, i64, i64) =
            self.connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
        self.log_held = busy;
        self.checkpoint_pending = busy || log != checkpointed;
        Ok(())
    }

    pub(super) fn checkpoint_after_batch(&mut self) {
        if let Err(error) = self.checkpoint() {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"index_checkpoint_failed","detail":error.to_string()}),
            );
        }
    }

    /// Whether a reader still held the log. Another try at once waits for it,
    /// but one after a failed checkpoint, as on a full disk, would spin.
    pub(crate) fn deferred(&self) -> bool {
        self.log_held
    }

    pub(super) fn retry_checkpoint(&mut self) -> Result<(), Failure> {
        if self.checkpoint_pending {
            self.checkpoint()?;
            if self.checkpoint_pending {
                return Err("source index batch deferred while its WAL checkpoint is busy".into());
            }
        }
        Ok(())
    }
}

fn delete_workspaces(tx: &rusqlite::Transaction<'_>, workspaces: &[String]) -> Result<(), Failure> {
    for workspace in workspaces {
        for table in WORKSPACE_TABLES.iter().chain(&["roots"]) {
            tx.execute(
                &format!("DELETE FROM {table} WHERE workspace_id = ?1"),
                [workspace],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ScanView;
    use std::{
        collections::BTreeMap,
        fs,
        time::{Duration, Instant},
    };

    /// The bytes the index at `path` takes on disk: the file and its log.
    fn size_on_disk(path: &std::path::Path) -> u64 {
        let of = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            fs::metadata(name).map_or(0, |meta| meta.len())
        };
        of("") + of("-wal")
    }

    /// A real index file and real source files: what is verified is how big
    /// the file on disk gets, which only SQLite itself decides.
    #[test]
    fn the_file_stays_bounded_across_many_workspaces_added_and_removed() {
        let dir = std::env::temp_dir().join(format!("ls-graph-compact-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let body: String = (0..300)
            .map(|n| format!("pub fn function_number_{n}(value: u32) -> u32 {{ value + {n} }}\n"))
            .collect();
        fs::write(dir.join("src/lib.rs"), &body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let scan = ScanView {
            files: BTreeMap::from([("src/lib.rs".to_owned(), digest)]),
            ..ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let mut index = Index::open(&path).unwrap();
        let index_one = |index: &mut Index, id: &str| {
            index
                .update(id, &dir, 0, &scan, Instant::now() + Duration::from_secs(30))
                .unwrap();
        };
        index_one(&mut index, "keep");
        let one_workspace = {
            index.retain(&["keep".to_owned()]).unwrap();
            size_on_disk(&path)
        };
        for round in 0..40 {
            index_one(&mut index, &format!("gone-{round}"));
            assert_eq!(
                index.retain(&["keep".to_owned()]).unwrap(),
                1,
                "round {round}"
            );
        }
        let after = size_on_disk(&path);
        assert!(
            after <= one_workspace * 2,
            "40 removed workspaces left {after} bytes; one live workspace takes {one_workspace}"
        );
        let rows: i64 = index
            .connection
            .query_row(
                "SELECT COUNT(DISTINCT workspace_id) FROM symbols",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 1);
        assert_eq!(index.retain(&[]).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_checkpoint_that_fails_waits_for_the_next_scan() {
        let dir = std::env::temp_dir().join(format!("ls-graph-failed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.sqlite3");
        let mut index = Index::open(&path).unwrap();
        let scan = ScanView::default();
        let far = Instant::now() + Duration::from_secs(30);
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM files;")
            .unwrap();
        index.update("one", &dir, 0, &scan, far).unwrap();
        assert!(index.update("one", &dir, 0, &scan, far).is_err());
        assert!(index.deferred(), "a reader holds the log");
        reader.execute_batch("COMMIT").unwrap();

        index.connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        let failed = index.update("one", &dir, 0, &scan, far).unwrap_err();
        assert!(!failed.to_string().contains("deferred"), "{failed}");
        assert!(!index.deferred(), "no reader holds the log: {failed}");
        index.connection.execute_batch("COMMIT").unwrap();
        index.update("one", &dir, 0, &scan, far).unwrap();
        assert!(!index.checkpoint_pending);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forget_removes_named_workspaces_even_when_none_remain() {
        let dir = std::env::temp_dir().join(format!("ls-graph-forget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let body = "pub fn lone() -> u32 { 1 }\n";
        fs::write(dir.join("src/lib.rs"), body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let scan = ScanView {
            files: BTreeMap::from([("src/lib.rs".to_owned(), digest)]),
            ..ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let mut index = Index::open(&path).unwrap();
        index
            .update(
                "only",
                &dir,
                0,
                &scan,
                Instant::now() + Duration::from_secs(30),
            )
            .unwrap();
        assert_eq!(index.retain(&[]).unwrap(), 0);
        assert_eq!(index.forget(&["only".to_owned()]).unwrap(), 1);
        assert_eq!(index.forget(&["only".to_owned()]).unwrap(), 0);
        for table in WORKSPACE_TABLES.iter().chain(&["roots"]) {
            let count: i64 = index
                .connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE workspace_id = 'only'"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 0, "{table} still has rows");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
