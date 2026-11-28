//! Keeping the index file as small as the checkouts it serves need.
//!
//! The index is derived and rebuildable, so it holds rows only for the
//! workspaces that are registered now. A workspace that was removed leaves
//! its rows behind until `retain` forgets them, and SQLite never returns
//! freed pages to the disk by itself: `retain` also compacts the file.

use super::{Failure, Index};
use rusqlite::params_from_iter;

/// Every table keyed by workspace.
const TABLES: [&str; 12] = [
    "files",
    "unread",
    "scan_summary",
    "symbols",
    "refs",
    "imports",
    "baselines",
    "calls",
    "roots",
    "inflight_files",
    "inflight",
    "retries",
];

/// Compact when at least this share of the file's pages (a fifth) is free.
const FREE_SHARE: i64 = 5;

/// What one `retain` did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Retained {
    /// Workspaces whose rows were forgotten.
    pub(crate) forgotten: u32,
    /// Whether the file was compacted.
    pub(crate) compacted: bool,
}

impl Index {
    /// Forget every workspace not in `live`, then compact the file when much
    /// of it is free. Without `live` entries nothing is forgotten, so a
    /// caller that could not list the registered workspaces cannot empty the
    /// index.
    pub(crate) fn retain(&mut self, live: &[String]) -> Result<Retained, Failure> {
        let mut retained = Retained::default();
        if !live.is_empty() {
            let transaction = self.connection.transaction()?;
            let marks = vec!["?"; live.len()].join(",");
            let gone: Vec<String> = {
                let mut statement = transaction.prepare(&format!(
                    "SELECT workspace_id FROM roots WHERE workspace_id NOT IN ({marks})
                     UNION SELECT workspace_id FROM files WHERE workspace_id NOT IN ({marks})
                     UNION SELECT workspace_id FROM passes WHERE workspace_id NOT IN ({marks})"
                ))?;
                let arguments = live.iter().chain(live).chain(live);
                statement
                    .query_map(params_from_iter(arguments), |row| row.get(0))?
                    .collect::<Result<_, _>>()?
            };
            for workspace in &gone {
                for table in TABLES.iter().chain(&["passes"]) {
                    transaction.execute(
                        &format!("DELETE FROM {table} WHERE workspace_id = ?1"),
                        [workspace],
                    )?;
                }
            }
            transaction.commit()?;
            retained.forgotten = u32::try_from(gone.len()).unwrap_or(u32::MAX);
        }
        let pages: i64 = self
            .connection
            .pragma_query_value(None, "page_count", |row| row.get(0))?;
        let free: i64 = self
            .connection
            .pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        if free > 0 && free * FREE_SHARE >= pages {
            self.connection.execute_batch("VACUUM")?;
            retained.compacted = true;
        }
        // Return the log's pages too: it can outgrow the file it protects.
        let _: (i64, i64, i64) =
            self.connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        Ok(retained)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ScanView;
    use std::{collections::BTreeMap, fs, time::Duration, time::Instant};

    /// The bytes the index at `path` takes on disk: the file and its log.
    fn size_on_disk(path: &std::path::Path) -> u64 {
        let of = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            std::fs::metadata(name).map_or(0, |meta| meta.len())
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
        let digest = crate::sha256::hex(&crate::sha256::digest(body.as_bytes()));
        let scan = ScanView {
            files: BTreeMap::from([("src/lib.rs".to_owned(), digest)]),
            ..ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let mut index = Index::open(&path).unwrap();
        let index_one = |index: &mut Index, id: &str| {
            index
                .update(
                    id,
                    &dir,
                    0,
                    &scan,
                    1,
                    Instant::now() + Duration::from_secs(30),
                )
                .unwrap();
        };
        index_one(&mut index, "keep");
        let one_workspace = {
            index.retain(&["keep".to_owned()]).unwrap();
            size_on_disk(&path)
        };
        for round in 0..40 {
            let id = format!("gone-{round}");
            index_one(&mut index, &id);
            let live = ["keep".to_owned()];
            let retained = index.retain(&live).unwrap();
            assert_eq!(retained.forgotten, 1, "round {round}");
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
        // No live workspaces listed: nothing is forgotten.
        assert_eq!(index.retain(&[]).unwrap().forgotten, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
