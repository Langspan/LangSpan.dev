//! Read queries over the index: definitions, mentions and what depends on them.

use super::{write::aside, *};
use langspan_core::{GraphCoverage, NameRef, SymbolRef};
use rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};

/// The project of workspace `?1`: only its rows are read for a name, however
/// many other projects have the name too.
const OWN: &str = "project = (SELECT project FROM roots WHERE workspace_id = ?1)";

const IN_FILES: &str = "files f CROSS JOIN symbols s ON s.name = ?2 AND s.content = f.content
    AND s.project = (SELECT project FROM roots WHERE workspace_id = ?1)
    WHERE f.workspace_id = ?1";

type Mentions = Vec<(String, u32)>;

const SYMBOL: &str = "path, name, kind, line, end_line, signature, exported, digest";

/// The index holds no planner statistics, so to avoid a sort SQLite will walk every
/// row of a workspace in `ORDER BY`/`GROUP BY` order rather than seek the few rows of
/// one path or name. Unary `+` (or `INDEXED BY`) below keeps those seeks.
impl Index {
    /// Which of the files `among` mention which of `names`.
    pub(crate) fn mentioned_among(
        &self,
        of: &crate::ids::registration::Registration,
        names: &BTreeSet<String>,
        among: &[String],
    ) -> Result<langspan_core::Mentioned, Failure> {
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            return Ok(langspan_core::Mentioned::new());
        }
        let rows: Vec<(String, String)> = self.query_all(
            "SELECT m.name, f.path FROM json_each(?3) d
             CROSS JOIN files f ON f.workspace_id = ?1 AND f.path = d.value
             CROSS JOIN mentions m INDEXED BY mentions_by_content ON m.content = f.content
             WHERE +m.name IN (SELECT value FROM json_each(?2))",
            params![
                of.workspace_id,
                serde_json::to_string(names)?,
                serde_json::to_string(among)?
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut found = langspan_core::Mentioned::new();
        for (name, path) in rows {
            found.entry(name).or_default().insert(path);
        }
        Ok(found)
    }

    pub(crate) fn inflight_callers(
        &self,
        of: &crate::ids::registration::Registration,
        names: &[String],
    ) -> Result<(Vec<(String, String)>, bool), Failure> {
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            return Ok((Vec::new(), false));
        }
        let snapshot = self.connection.unchecked_transaction()?;
        let all_read = self.query_one(
            "SELECT EXISTS(SELECT 1 FROM scan_summary WHERE workspace_id = ?1)
             AND NOT EXISTS(SELECT 1 FROM files f INDEXED BY files_changed
                 WHERE f.workspace_id = ?1 AND f.dirty
                 AND f.behind AND f.oversize_digest IS NOT f.scan_digest
                 AND NOT EXISTS(SELECT 1 FROM retries r WHERE r.workspace_id = ?1
                     AND r.path = f.path AND r.stage = ?2 AND r.version = f.scan_digest
                     AND r.failures >= ?3))
             AND NOT EXISTS(SELECT 1 FROM files WHERE workspace_id = ?4)",
            params![
                of.workspace_id,
                Retries::INDEX,
                Retries::ATTEMPTS,
                aside(&of.workspace_id)
            ],
            |row| row.get(0),
        )?;
        let callers = self.query_all(
            &format!(
                "SELECT n.value, f.path FROM files f INDEXED BY files_changed
                 CROSS JOIN json_each(?2) n
                 WHERE f.workspace_id = ?1 AND f.dirty
                 AND EXISTS(SELECT 1 FROM mentions m WHERE m.name = n.value AND {OWN}
                 AND m.content = f.content) ORDER BY f.path"
            ),
            params![of.workspace_id, serde_json::to_string(names)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        snapshot.commit()?;
        Ok((callers, all_read))
    }

    /// Of the files `among`, those that mention `name`, each with its digest,
    /// in path order.
    pub(crate) fn mentioning<'a>(
        &self,
        workspace_id: &str,
        name: &str,
        among: impl IntoIterator<Item = &'a String>,
    ) -> Result<Vec<(String, String)>, Failure> {
        let among = serde_json::to_string(&among.into_iter().collect::<Vec<_>>())?;
        self.query_all(
            &format!(
                "SELECT f.path, f.digest FROM json_each(?3) d CROSS JOIN files f
                 WHERE f.workspace_id = ?1 AND f.path = d.value
                 AND EXISTS (SELECT 1 FROM mentions m WHERE m.name = ?2 AND {OWN}
                             AND m.content = f.content) ORDER BY f.path"
            ),
            params![workspace_id, name, among],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Whether `workspace_id`'s project mentions `name` in 256 contents.
    fn mentioned_widely(&self, workspace_id: &str, name: &str) -> Result<bool, Failure> {
        self.widely("mentions", workspace_id, name)
    }

    pub(crate) fn defined_widely(&self, workspace_id: &str, name: &str) -> Result<bool, Failure> {
        self.widely("symbols", workspace_id, name)
    }

    fn widely(&self, table: &str, workspace_id: &str, name: &str) -> Result<bool, Failure> {
        self.query_one(
            &format!(
                "SELECT COUNT(*) = 256
                 FROM (SELECT DISTINCT content FROM {table} WHERE name = ?2 AND {OWN} LIMIT 256)"
            ),
            [workspace_id, name],
            |r| r.get(0),
        )
    }

    pub(super) fn files_mentioning(
        &self,
        workspace_id: &str,
        name: &str,
        limit: usize,
    ) -> Result<Vec<String>, Failure> {
        self.query_all(
            "SELECT path FROM mentioned WHERE workspace_id = ?1 AND name = ?2 LIMIT ?3",
            params![workspace_id, name, limit as i64],
            |r| r.get(0),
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
        let (indexable, current, partial, blind_indexed): (u32, u32, u32, u32) = self
            .query_opt(
                "SELECT files, files - behind, partial, blind - (
                        SELECT count(*) FROM unread u CROSS JOIN files f USING (workspace_id, path)
                        WHERE u.workspace_id = ?1 AND f.blind)
                 FROM totals WHERE workspace_id = ?1",
                [workspace_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?
            .unwrap_or_default();
        let unread: Option<u32> = self.query_opt(
            "SELECT unread FROM scan_summary WHERE workspace_id = ?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        // `Index::open` and `unlook` clear the summary, so none means no scan yet.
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
        let from = match path {
            Some(_) => format!("{IN_FILES} AND path = ?4"),
            None => format!(
                "{} AND ?4 IS NULL",
                self.first_of(workspace_id, name, limit)?
            ),
        };
        let sql = format!(
            "SELECT path, name, kind, line, end_line, body_digest FROM {from}
             ORDER BY path, line, place LIMIT ?3"
        );
        self.query_all(&sql, params![workspace_id, name, limit + 1, path], |r| {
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

    /// Where to read the first `limit` definitions of `name` by path: all and
    /// sort, or file by file, about `limit * files / definitions` files.
    fn first_of(
        &self,
        workspace_id: &str,
        name: &str,
        limit: u32,
    ) -> Result<&'static str, Failure> {
        let files: Option<i64> = self.query_opt(
            "SELECT files FROM totals WHERE workspace_id = ?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        let many = (files.unwrap_or_default() * i64::from(limit)).isqrt();
        let common: bool = self.query_one(
            &format!(
                "SELECT count(*) = ?3 FROM (SELECT 1 FROM symbols WHERE name = ?2 AND {OWN} LIMIT ?3)"
            ),
            params![workspace_id, name, many],
            |r| r.get(0),
        )?;
        Ok(match common {
            true => IN_FILES,
            false => "defined WHERE workspace_id = ?1 AND name = ?2",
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
        let from = self.first_of(workspace_id, name, limit)?;
        self.query_all(
            &format!("SELECT {SYMBOL} FROM {from} ORDER BY path, line, place LIMIT ?3"),
            params![workspace_id, name, limit + 1],
            symbol_row,
        )
    }

    /// What tells whether a change still stands, for each `(name, path)` of
    /// `asked`: the definitions of the name there, and one wherever it is.
    pub(crate) fn definitions_left(
        &self,
        workspace_id: &str,
        asked: &BTreeSet<(String, String)>,
    ) -> Result<Vec<SymbolRef>, Failure> {
        let there = format!("SELECT {SYMBOL} FROM {IN_FILES} AND path = ?3");
        let anywhere =
            format!("SELECT {SYMBOL} FROM defined WHERE workspace_id = ?1 AND name = ?2 LIMIT 1");
        let mut found = Vec::new();
        for (name, path) in asked {
            found.extend(self.query_all::<_, Vec<_>>(
                &there,
                params![workspace_id, name, path],
                symbol_row,
            )?);
            found.extend(self.query_opt(&anywhere, params![workspace_id, name], symbol_row)?);
        }
        Ok(found)
    }

    pub(crate) fn symbols_in(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<Vec<SymbolRef>, Failure> {
        self.query_all(
            &format!(
                "SELECT {SYMBOL} FROM files f CROSS JOIN symbols s INDEXED BY symbols_by_content
                 ON s.content = f.content
                 WHERE workspace_id = ?1 AND path = ?2 ORDER BY line, place"
            ),
            params![workspace_id, path],
            symbol_row,
        )
    }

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
                "SELECT {SYMBOL} FROM defined
                 WHERE workspace_id = ?1 AND name = json_extract(?2, '$.name')
                 AND (path IN (SELECT value FROM json_each(?2, '$.own'))
                      OR path IN (SELECT value FROM json_each(?2, '$.peers')))
                 ORDER BY path IN (SELECT value FROM json_each(?2, '$.own')) DESC,
                          path IN (SELECT value FROM json_each(?2, '$.peers')) DESC,
                          exported DESC, path, line, place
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
            "SELECT count(*) FROM defined WHERE workspace_id = ?1 AND name = ?2",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        Ok((found, total))
    }

    /// Files mentioning `name` with mention counts: top `RANK_CANDIDATES` plus
    /// every path in `paths`, with total file count (roadmap C2). Of a name
    /// that is `mentioned_widely`, only those in `paths`, and no count.
    pub(crate) fn mention_counts(
        &self,
        workspace_id: &str,
        name: &str,
        paths: &[String],
    ) -> Result<(Mentions, Option<u32>), Failure> {
        let listed: Mentions = self.query_all(
            &format!(
                "SELECT f.path, json_array_length(m.lines) FROM json_each(?3) d
                 CROSS JOIN files f ON f.workspace_id = ?1 AND f.path = d.value
                 CROSS JOIN mentions m ON m.name = ?2 AND {OWN} AND m.content = f.content"
            ),
            params![workspace_id, name, serde_json::to_string(paths)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if self.mentioned_widely(workspace_id, name)? {
            return Ok((listed, None));
        }
        let mut files: BTreeMap<String, u32> = self.query_all(
            "SELECT path, json_array_length(lines) AS mentions FROM mentioned
             WHERE workspace_id = ?1 AND name = ?2 ORDER BY mentions DESC, path LIMIT ?3",
            params![workspace_id, name, langspan_core::RANK_CANDIDATES],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        files.extend(listed);
        let total = self.query_one(
            "SELECT count(*) FROM mentioned WHERE workspace_id = ?1 AND name = ?2",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        Ok((files.into_iter().collect(), Some(total)))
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

#[cfg(test)]
mod tests {
    use super::Index;

    #[test]
    fn only_an_asked_file_that_mentions_an_asked_name_is_found() {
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
                 INSERT INTO mentions VALUES ('foo', 1, 1, '[1]'), ('foo', 1, 2, '[2]');
                 INSERT INTO roots VALUES ('w', '/w', 0, 1);",
            )
            .unwrap();
        let names = ["bar", "foo"].map(str::to_owned).into();
        let asked = ["b.rs".into(), "c.rs".into()];
        let mut of = crate::ids::registration::Registration {
            workspace_id: "w".into(),
            root: "/w".into(),
            revision: 0,
        };
        assert_eq!(
            index.mentioned_among(&of, &names, &asked).unwrap(),
            [("foo".to_owned(), ["b.rs".to_owned()].into())].into()
        );
        of.revision = 1;
        assert!(
            index
                .mentioned_among(&of, &names, &asked)
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
