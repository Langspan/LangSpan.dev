//! Read queries over the index: definitions, mentions and what depends on them.

use super::*;
use langspan_core::{GraphCoverage, NameRef, SymbolRef};
use langspan_graph::Language;
use rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};

/// Every project's contents that mention a name, counted up to 256.
pub(super) const CONTENTS_WITH_NAME: &str =
    "SELECT COUNT(*) FROM (SELECT 1 FROM mentions WHERE name = ?1 LIMIT 256)";
pub(super) const MENTIONING_BY_NAME: &str = "SELECT f.path FROM mentions m
     CROSS JOIN files f INDEXED BY files_by_content
     ON f.content = m.content AND f.workspace_id = ?1
     WHERE m.name = ?2 AND m.lines != '[]' LIMIT ?3";
pub(super) const MENTIONING_BY_FILE: &str = "SELECT f.path FROM files f
     CROSS JOIN mentions m ON m.name = ?2 AND m.content = f.content
     WHERE f.workspace_id = ?1 AND m.lines != '[]' LIMIT ?3";

const SYMBOL_SELECT: &str =
    "SELECT s.path, s.name, s.kind, s.line, s.end_line, s.signature, s.exported, f.digest
     FROM symbols s JOIN files f ON f.workspace_id = s.workspace_id AND f.path = s.path";

/// The index holds no planner statistics, so to avoid a sort SQLite will walk every
/// row of a workspace in `ORDER BY`/`GROUP BY` order rather than seek the few rows of
/// one path or name. Unary `+` (or `INDEXED BY`) below keeps those seeks.
impl Index {
    /// Files of `workspace_id` mentioning any of `names`, other than `except`,
    /// in path order, at most `NOTICE_DEPENDENTS` (issue #194).
    pub(crate) fn dependents(
        &self,
        workspace_id: &str,
        except: Option<&str>,
        names: &[&str],
    ) -> Result<Vec<String>, Failure> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        self.query_all(
            "SELECT DISTINCT path FROM mentioned
             WHERE workspace_id = ?1 AND name IN (SELECT value FROM json_each(?2))
               AND (?3 IS NULL OR path != ?3)
             ORDER BY path LIMIT ?4",
            params![
                workspace_id,
                serde_json::to_string(names)?,
                except,
                langspan_core::NOTICE_DEPENDENTS as i64
            ],
            |r| r.get(0),
        )
    }

    pub(crate) fn inflight_callers(
        &self,
        of: &crate::ids::registration::Registration,
        names: &[String],
    ) -> Result<(Vec<(String, String)>, bool), Failure> {
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            return Ok((Vec::new(), false));
        }
        let scanned = self.query_one(
            "SELECT EXISTS(SELECT 1 FROM scan_summary WHERE workspace_id = ?1)",
            [&of.workspace_id],
            |row| row.get(0),
        )?;
        self.query_all(
            "SELECT n.value, f.path FROM inflight_files i
             CROSS JOIN files f USING (workspace_id, path) CROSS JOIN json_each(?2) n
             WHERE i.workspace_id = ?1
             AND EXISTS(SELECT 1 FROM mentions m WHERE m.name = n.value
             AND m.content = f.content AND m.lines != '[]') ORDER BY f.path",
            params![of.workspace_id, serde_json::to_string(names)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map(|callers| (callers, scanned))
    }

    pub(crate) fn caller_candidates(
        &self,
        of: &crate::ids::registration::Registration,
        name: &str,
        dirty: &[&String],
    ) -> Result<Vec<(String, String)>, Failure> {
        self.query_all(
            "SELECT f.path, f.digest FROM json_each(?3) d CROSS JOIN files f
             WHERE f.workspace_id = ?1 AND f.path = d.value
             AND EXISTS (SELECT 1 FROM mentions m WHERE m.name = ?2
                         AND m.content = f.content AND m.lines != '[]') ORDER BY f.path",
            params![of.workspace_id, name, serde_json::to_string(dirty)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// The query that finds a name's files soonest: from the name while few
    /// contents have it, otherwise from this workspace's files, so that other
    /// projects never add more than those few.
    pub(super) fn mentioning_query(&self, name: &str) -> Result<&'static str, Failure> {
        let contents: i64 = self.query_one(CONTENTS_WITH_NAME, [name], |r| r.get(0))?;
        Ok(if contents < 256 {
            MENTIONING_BY_NAME
        } else {
            MENTIONING_BY_FILE
        })
    }

    pub(super) fn files_mentioning(
        &self,
        workspace_id: &str,
        name: &str,
        limit: usize,
    ) -> Result<Vec<String>, Failure> {
        self.query_all(
            self.mentioning_query(name)?,
            params![workspace_id, name, limit as i64],
            |r| r.get(0),
        )
    }

    /// Files mentioning `name` or importing `name` or `module_name(path)`,
    /// restricted to `among`, in path order, at most `limit`.
    pub(crate) fn mentioning(
        &self,
        workspace_id: &str,
        (path, name): (&str, &str),
        imports: &[(String, String)],
        among: &BTreeSet<String>,
        limit: usize,
    ) -> Result<Vec<String>, Failure> {
        let module = module_name(path);
        let mut found: BTreeSet<String> =
            BTreeSet::from_iter(self.files_mentioning(workspace_id, name, 4096)?);
        for (file, target) in imports {
            if import_tail(target).is_some_and(|last| last == name || Some(last) == module) {
                found.insert(file.clone());
            }
        }
        Ok(found
            .into_iter()
            .filter(|file| among.contains(file))
            .take(limit)
            .collect())
    }

    /// Import targets of files in `among`, as `(path, target)`.
    pub(crate) fn imports_of(
        &self,
        workspace_id: &str,
        among: &BTreeSet<String>,
    ) -> Result<Vec<(String, String)>, Failure> {
        self.query_all(
            "SELECT path, target FROM imports
             WHERE workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2))",
            params![workspace_id, serde_json::to_string(among)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Run `reads` and measure coverage from one WAL read snapshot for `of`.
    /// Returns default values when the index has not started `of` yet.
    pub(crate) fn with_coverage<T: Default>(
        &self,
        of: &crate::ids::registration::Registration,
        reads: impl FnOnce(&Self) -> Result<T, Failure>,
    ) -> Result<(T, GraphCoverage), Failure> {
        let snapshot = self.connection.unchecked_transaction()?;
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            snapshot.commit()?;
            return Ok((T::default(), GraphCoverage::default()));
        }
        let answer = reads(self)?;
        let coverage = self.coverage(&of.workspace_id)?;
        snapshot.commit()?;
        Ok((answer, coverage))
    }

    fn coverage(&self, workspace_id: &str) -> Result<GraphCoverage, Failure> {
        let (indexable, current, partial, blind_indexed): (u32, u32, u32, u32) = self.query_one(
            "SELECT count(*), coalesce(sum(digest IS scan_digest), 0), coalesce(sum(partial), 0),
                    coalesce(sum((partial = 1 OR digest IS NOT scan_digest) AND NOT EXISTS (
                        SELECT 1 FROM unread u WHERE u.workspace_id = f.workspace_id
                        AND u.path = f.path)), 0)
             FROM files f WHERE workspace_id = ?1",
            [workspace_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let unread: Option<u32> = self.query_opt(
            "SELECT unread FROM scan_summary WHERE workspace_id = ?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        // `Index::open` clears the summaries, so none means no scan yet.
        let scan_running = unread.is_none();
        Ok(GraphCoverage {
            indexable_files: indexable,
            current_files: if scan_running { 0 } else { current },
            scan_running,
            partial_files: partial,
            scanned: indexable > 0 || unread.is_some(),
            blind_in_scope: blind_indexed.saturating_add(unread.unwrap_or_default()),
        })
    }

    fn symbols_where(
        &self,
        clause: &str,
        workspace_id: &str,
        value: &str,
        limit: u32,
    ) -> Result<Vec<SymbolRef>, Failure> {
        self.query_all(
            &format!("{SYMBOL_SELECT} WHERE s.workspace_id = ?1 AND {clause} ORDER BY +s.path, s.line LIMIT ?3"),
            params![workspace_id, value, limit],
            symbol_row,
        )
    }

    /// Definitions named `name` with body digests, in `path` or across the
    /// workspace, at most `limit + 1` (roadmap E1). Path is filtered before
    /// the limit so other files never crowd out `path` (review comment 4713922965).
    pub(crate) fn anchor_definitions(
        &self,
        workspace_id: &str,
        path: Option<&str>,
        name: &str,
        limit: u32,
    ) -> Result<Vec<SymbolRef>, Failure> {
        let sql = match path {
            Some(_) => {
                "SELECT path, name, kind, line, end_line, body_digest FROM symbols
                 WHERE workspace_id = ?1 AND name = ?2 AND path = ?4 ORDER BY line LIMIT ?3"
            }
            None => {
                "SELECT path, name, kind, line, end_line, body_digest FROM symbols
                 WHERE workspace_id = ?1 AND name = ?2 AND ?4 IS NULL ORDER BY +path, line LIMIT ?3"
            }
        };
        self.query_all(sql, params![workspace_id, name, limit + 1, path], |r| {
            Ok(SymbolRef {
                path: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                line: r.get(3)?,
                end_line: r.get(4)?,
                body_digest: Some(r.get(5)?),
                ..SymbolRef::default()
            })
        })
    }

    fn filter_paths(
        &self,
        workspace_id: &str,
        paths: &BTreeSet<String>,
        sql: &str,
        want_present: bool,
    ) -> Result<BTreeSet<String>, Failure> {
        let mut stmt = self.connection.prepare_cached(sql)?;
        let mut out = BTreeSet::new();
        for path in paths {
            if stmt.exists(params![workspace_id, path])? == want_present {
                out.insert(path.clone());
            }
        }
        Ok(out)
    }

    /// Of `paths`, those indexed cleanly at their last scanned content (roadmap E1).
    pub(crate) fn fresh(
        &self,
        workspace_id: &str,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Failure> {
        self.filter_paths(
            workspace_id,
            paths,
            "SELECT 1 FROM files WHERE workspace_id = ?1 AND path = ?2
             AND digest IS scan_digest AND partial = 0 AND NOT EXISTS (
                SELECT 1 FROM unread u WHERE u.workspace_id = ?1 AND u.path = ?2)",
            true,
        )
    }

    /// Of `paths`, those the index holds no file row for (roadmap E1).
    pub(crate) fn absent(
        &self,
        workspace_id: &str,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Failure> {
        self.filter_paths(
            workspace_id,
            paths,
            "SELECT 1 FROM files WHERE workspace_id = ?1 AND path = ?2",
            false,
        )
    }

    /// Definitions named `name`, at most `limit + 1` so truncation shows.
    pub fn symbol(
        &self,
        workspace_id: &str,
        name: &str,
        limit: u32,
    ) -> Result<Vec<SymbolRef>, Failure> {
        self.symbols_where("s.name = ?2", workspace_id, name, limit + 1)
    }

    /// Definitions in `path`, in line order, at most `limit`.
    pub(crate) fn symbols_in(
        &self,
        workspace_id: &str,
        path: &str,
        limit: u32,
    ) -> Result<Vec<SymbolRef>, Failure> {
        self.symbols_where("s.path = ?2", workspace_id, path, limit)
    }

    /// Mentions of `name`.
    pub(crate) fn references(
        &self,
        workspace_id: &str,
        name: &str,
        limit: u32,
    ) -> Result<Vec<NameRef>, Failure> {
        self.query_all(
            "SELECT m.path, m.name, l.value, m.digest
             FROM (SELECT * FROM mentioned WHERE workspace_id = ?1 AND name = ?2
                   ORDER BY path LIMIT ?3) m, json_each(m.lines) l
             ORDER BY m.path, l.value LIMIT ?3",
            params![workspace_id, name, limit + 1],
            |r| {
                Ok(NameRef {
                    path: r.get(0)?,
                    name: r.get(1)?,
                    line: r.get(2)?,
                    digest: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                })
            },
        )
    }

    /// Distinct files mentioning `name`, in path order, at most `limit + 1`.
    pub(crate) fn mentioned_in(
        &self,
        workspace_id: &str,
        name: &str,
        limit: u32,
    ) -> Result<Vec<String>, Failure> {
        self.query_all(
            "SELECT path FROM mentioned WHERE workspace_id = ?1 AND name = ?2
             ORDER BY path LIMIT ?3",
            params![workspace_id, name, limit + 1],
            |r| r.get(0),
        )
    }

    /// Definitions named `name` to rank (roadmap C2): the first
    /// `RANK_CANDIDATES` in path order plus the first `RANK_CANDIDATES` in the
    /// caller's and peers' files, with total count (review comment 4709803063).
    pub(crate) fn rank_candidates(
        &self,
        workspace_id: &str,
        name: &str,
        inputs: &langspan_core::RankInputs,
    ) -> Result<(Vec<SymbolRef>, u32), Failure> {
        let mut found = self.symbol(
            workspace_id,
            name,
            langspan_core::RANK_CANDIDATES.saturating_sub(1),
        )?;
        let own: Vec<&String> = inputs.own.keys().collect();
        let peers: Vec<&String> = inputs.peers.keys().collect();
        let asked = serde_json::json!({"name": name, "own": own, "peers": peers}).to_string();
        let more: Vec<SymbolRef> = self.query_all(
            &format!(
                "{SYMBOL_SELECT}
                 WHERE s.workspace_id = ?1 AND s.name = json_extract(?2, '$.name')
                 AND (s.path IN (SELECT value FROM json_each(?2, '$.own'))
                      OR s.path IN (SELECT value FROM json_each(?2, '$.peers')))
                 ORDER BY s.path IN (SELECT value FROM json_each(?2, '$.own')) DESC,
                          s.path IN (SELECT value FROM json_each(?2, '$.peers')) DESC,
                          s.exported DESC, s.path, s.line
                 LIMIT ?3"
            ),
            params![workspace_id, asked, langspan_core::RANK_CANDIDATES],
            symbol_row,
        )?;
        found.extend(more);
        found.sort_by(|a, b| {
            (&a.path, a.line, a.end_line, &a.kind, &a.signature).cmp(&(
                &b.path,
                b.line,
                b.end_line,
                &b.kind,
                &b.signature,
            ))
        });
        found.dedup();
        let total = self.query_one(
            "SELECT count(*) FROM symbols WHERE workspace_id = ?1 AND name = ?2",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        Ok((found, total))
    }

    /// Files mentioning `name` with mention counts: top `RANK_CANDIDATES` plus
    /// every path in `paths`, with total file count (roadmap C2).
    pub(crate) fn mention_counts(
        &self,
        workspace_id: &str,
        name: &str,
        paths: &[String],
    ) -> Result<(Vec<(String, u32)>, u32), Failure> {
        let mut files: BTreeMap<String, u32> = self.query_all(
            "SELECT path, json_array_length(lines) AS mentions FROM mentioned
             WHERE workspace_id = ?1 AND name = ?2 ORDER BY mentions DESC, path LIMIT ?3",
            params![workspace_id, name, langspan_core::RANK_CANDIDATES],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let listed: Vec<(String, u32)> = self.query_all(
            "SELECT path, json_array_length(lines) FROM mentioned
             WHERE workspace_id = ?1 AND name = ?2
             AND path IN (SELECT value FROM json_each(?3))",
            params![workspace_id, name, serde_json::to_string(paths)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        files.extend(listed);
        let total = self.query_one(
            "SELECT count(*) FROM mentioned WHERE workspace_id = ?1 AND name = ?2",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        Ok((files.into_iter().collect(), total))
    }
}

fn symbol_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SymbolRef> {
    Ok(SymbolRef {
        path: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        line: r.get(3)?,
        end_line: r.get(4)?,
        signature: r.get(5)?,
        exported: r.get(6)?,
        digest: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
        ..SymbolRef::default()
    })
}

/// The module name a file is imported by: its stem, or its directory for Go
/// and index/root files (`mod`, `lib`, `main`, `index`, `__init__`).
fn module_name(path: &str) -> Option<&str> {
    let mut parts = path.rsplit('/');
    let file = parts.next()?;
    let stem = file.split_once('.').map_or(file, |(s, _)| s);
    let by_directory = matches!(stem, "mod" | "lib" | "main" | "index" | "__init__")
        || Language::for_path(path) == Some(Language::Go);
    if by_directory {
        parts.next().filter(|d| !d.is_empty())
    } else {
        Some(stem).filter(|s| !s.is_empty())
    }
}

/// The last part of an import target as written (stripping quotes and source
/// extensions).
fn import_tail(target: &str) -> Option<&str> {
    const SOURCE: &[&str] = &[
        "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "py", "go", "rs",
    ];
    let target = target.trim().trim_matches(['"', '\'', '`']);
    let parts: Vec<&str> = target
        .split(['/', ':', '.', '\\'])
        .filter(|p| !p.is_empty())
        .collect();
    match parts.as_slice() {
        [.., last, ext] if SOURCE.contains(ext) && target.ends_with(&format!(".{ext}")) => {
            Some(last)
        }
        [.., last] => Some(last),
        [] => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Index;

    #[test]
    fn dependents_accepts_none_or_some_excluded_path() {
        let dir = std::env::temp_dir().join(format!("ls-graph-dep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("graph.sqlite3");
        let index = Index::open(&db).unwrap();
        index
            .connection
            .execute_batch(
                "INSERT INTO files(workspace_id, path, scan_digest, content)
                    VALUES ('w', 'a.rs', '', 1), ('w', 'b.rs', '', 2);
                 INSERT INTO mentions VALUES ('foo', 1, '[1]', '[]'), ('foo', 2, '[2]', '[]');",
            )
            .unwrap();
        assert_eq!(
            index.dependents("w", None, &["foo"]).unwrap(),
            vec!["a.rs", "b.rs"]
        );
        assert_eq!(
            index.dependents("w", Some("a.rs"), &["foo"]).unwrap(),
            vec!["b.rs"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
