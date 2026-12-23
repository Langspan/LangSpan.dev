//! Read queries over the index: symbols, references, impact, paths
//! between symbols and the repository map.

use super::write::read_exact_version;
use super::*;
use langspan_core::{GraphCoverage, NameRef, SymbolRef};
use langspan_graph::{Language, MAX_SOURCE_BYTES};
use rusqlite::params;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// The index holds no planner statistics, so to avoid a sort SQLite will walk every
/// row of a workspace in `ORDER BY`/`GROUP BY` order rather than seek the few rows of
/// one path or name. Unary `+` (or `INDEXED BY`) below keeps those seeks.
impl Index {
    pub(super) fn has_parsed(&self, ws: &str) -> Result<bool, Failure> {
        self.query_one(
            "SELECT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1 AND digest IS NOT NULL)
             OR (NOT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1)
                 AND EXISTS (SELECT 1 FROM passes WHERE workspace_id = ?1))",
            [ws],
            |row| row.get(0),
        )
    }

    pub(super) fn lists(&self, ws: &str, path: &str) -> Result<bool, Failure> {
        self.query_one(
            "SELECT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1 AND path = ?2)",
            params![ws, path],
            |row| row.get(0),
        )
    }

    pub(super) fn import_targets(&self, ws: &str, path: &str) -> Result<Vec<String>, Failure> {
        self.query_all(
            "SELECT DISTINCT target FROM imports WHERE workspace_id = ?1 AND path = ?2",
            params![ws, path],
            |row| row.get(0),
        )
    }

    pub(super) fn is_public(
        &self,
        ws: &str,
        path: &str,
        name: &str,
        base: Option<&str>,
    ) -> Result<bool, Failure> {
        let Some(version) = self.usable_version(ws, path)? else {
            return Ok(false);
        };
        Ok(base.is_none_or(|base| base == version)
            && self.query_one(
                "SELECT COUNT(*) = 1 AND MAX(public) IS 1 AND MAX(root_item) IS 1
                 FROM symbols INDEXED BY symbols_by_path
                 WHERE workspace_id = ?1 AND path = ?2 AND name = ?3",
                params![ws, path, name],
                |row| row.get::<_, bool>(0),
            )?)
    }

    /// The version whose rows are evidence for `path`: the scanned one or, until
    /// a pass has tried that, the one before it.
    pub(super) fn usable_version(&self, ws: &str, path: &str) -> Result<Option<String>, Failure> {
        self.query_opt(
            "SELECT digest FROM files f WHERE workspace_id = ?1 AND path = ?2
             AND digest IS NOT NULL AND partial = 0
             AND (digest = scan_digest OR (oversize_digest IS NOT scan_digest
                 AND NOT EXISTS (SELECT 1 FROM retries r WHERE r.workspace_id = ?1
                     AND r.path = ?2 AND r.stage = ?3 AND r.version = f.scan_digest)))
             AND NOT EXISTS (SELECT 1 FROM unread u WHERE u.workspace_id = ?1 AND u.path = ?2)",
            params![ws, path, super::head::Retries::INDEX],
            |row| row.get(0),
        )
    }

    pub(super) fn names(&self, ws: &str, path: &str, name: &str) -> Result<bool, Failure> {
        self.query_one(
            "SELECT EXISTS (SELECT 1 FROM calls INDEXED BY calls_by_callee
                 WHERE workspace_id = ?1 AND callee = ?3 AND path = ?2)
             OR EXISTS (SELECT 1 FROM refs r INDEXED BY refs_by_name
                 WHERE r.workspace_id = ?1 AND r.name = ?3 AND r.path = ?2
                 AND NOT EXISTS (SELECT 1 FROM imports i WHERE i.workspace_id = ?1 AND i.path = ?2
                     AND r.line BETWEEN i.line AND COALESCE(i.end_line, 2147483647)))",
            params![ws, path, name],
            |row| row.get(0),
        )
    }
}

const SYMBOL_SELECT: &str =
    "SELECT s.path, s.name, s.kind, s.line, s.end_line, s.signature, s.exported, f.digest
     FROM symbols s JOIN files f ON f.workspace_id = s.workspace_id AND f.path = s.path";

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
            "SELECT DISTINCT +path FROM refs
             WHERE workspace_id = ?1 AND name IN (SELECT value FROM json_each(?2))
               AND (?3 IS NULL OR path != ?3)
             ORDER BY +path LIMIT ?4",
            params![
                workspace_id,
                serde_json::to_string(names)?,
                except,
                langspan_core::NOTICE_DEPENDENTS as i64
            ],
            |r| r.get(0),
        )
    }

    pub(crate) fn has_inflight_callers(
        &self,
        of: &crate::ids::registration::Registration,
        names: &[String],
    ) -> Result<bool, Failure> {
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            return Ok(false);
        }
        self.query_one(
            "SELECT EXISTS(SELECT 1 FROM inflight_files f WHERE f.workspace_id = ?1
             AND EXISTS(SELECT 1 FROM refs r WHERE r.workspace_id = f.workspace_id
             AND r.path = f.path AND r.name IN (SELECT value FROM json_each(?2))))",
            params![of.workspace_id, serde_json::to_string(names)?],
            |row| row.get(0),
        )
    }

    pub(crate) fn data_version(&self) -> Result<i64, Failure> {
        self.query_one("PRAGMA data_version", [], |row| row.get(0))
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
             AND EXISTS (SELECT 1 FROM refs r WHERE r.workspace_id = ?1
                         AND r.name = ?2 AND r.path = f.path) ORDER BY f.path",
            params![of.workspace_id, name, serde_json::to_string(dirty)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Files mentioning `name` or importing `name` or `module_name(path)`,
    /// optionally restricted to `among`, in path order, at most `limit`.
    pub(crate) fn mentioning(
        &self,
        workspace_id: &str,
        (path, name): (&str, &str),
        imports: &[(String, String)],
        among: Option<&BTreeSet<String>>,
        limit: usize,
    ) -> Result<Vec<String>, Failure> {
        let module = module_name(path);
        let mut found: BTreeSet<String> = self.query_all(
            "SELECT DISTINCT path FROM refs WHERE workspace_id = ?1 AND name = ?2
             ORDER BY path LIMIT 4096",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        for (file, target) in imports {
            if import_tail(target).is_some_and(|last| last == name || Some(last) == module) {
                found.insert(file.clone());
            }
        }
        Ok(found
            .into_iter()
            .filter(|file| among.is_none_or(|set| set.contains(file)))
            .take(limit)
            .collect())
    }

    /// Import targets of files in `among`, or the first 20,000 across the
    /// workspace, as `(path, target)`.
    pub(crate) fn imports_of(
        &self,
        workspace_id: &str,
        among: Option<&BTreeSet<String>>,
    ) -> Result<Vec<(String, String)>, Failure> {
        match among {
            Some(set) if set.is_empty() => Ok(Vec::new()),
            Some(set) => self.query_all(
                "SELECT path, target FROM imports
                 WHERE workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2))",
                params![workspace_id, serde_json::to_string(set)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ),
            None => self.query_all(
                "SELECT path, target FROM imports WHERE workspace_id = ?1
                 ORDER BY path LIMIT 20000",
                [workspace_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ),
        }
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
        let unread: Option<(u32, u32)> = self.query_opt(
            "SELECT too_large, unscanned FROM scan_summary WHERE workspace_id = ?1",
            [workspace_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (too_large, unscanned) = unread.unwrap_or_default();
        // `Index::open` clears the summaries, so none means no scan yet.
        let scan_running = unread.is_none();
        Ok(GraphCoverage {
            indexable_files: indexable,
            current_files: if scan_running { 0 } else { current },
            scan_running,
            partial_files: partial,
            scanned: indexable > 0 || unread.is_some(),
            blind_in_scope: blind_indexed
                .saturating_add(too_large)
                .saturating_add(unscanned),
        })
    }

    /// Where the index is blind, at most `limit` paths per list in path order.
    pub(crate) fn blind_spots(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<langspan_core::BlindSpots, Failure> {
        let paths = |sql: &str| -> Result<(Vec<String>, u32), Failure> {
            let listed = self.query_all(
                &format!("SELECT path FROM ({sql}) ORDER BY path LIMIT ?2"),
                params![workspace_id, limit],
                |r| r.get(0),
            )?;
            let count = self.query_one(
                &format!("SELECT count(*) FROM ({sql})"),
                [workspace_id],
                |r| r.get(0),
            )?;
            Ok((listed, count))
        };
        const READ: &str = "workspace_id = ?1 AND path NOT IN
            (SELECT path FROM unread WHERE workspace_id = ?1)";
        let (never_clean, never_clean_count) = paths(&format!(
            "SELECT path FROM files WHERE {READ} AND digest IS NOT NULL AND baseline_digest IS NULL"
        ))?;
        let (waiting, waiting_count) = paths(&format!(
            "SELECT path FROM files WHERE {READ} AND digest IS NOT scan_digest
             AND oversize_digest IS NOT scan_digest"
        ))?;
        let (too_large, too_large_count) = paths(&format!(
            "SELECT path FROM files WHERE {READ} AND oversize_digest IS scan_digest
             AND digest IS NOT scan_digest
             UNION ALL SELECT path FROM unread WHERE workspace_id = ?1 AND reason = 'too_large'"
        ))?;
        let unscanned = self.query_all(
            "SELECT path FROM unread WHERE workspace_id = ?1 AND reason = 'unscanned'
             ORDER BY path LIMIT ?2",
            params![workspace_id, limit],
            |r| r.get(0),
        )?;
        let partial: Vec<langspan_core::PartialFile> = self.query_all(
            &format!(
                "SELECT path, partial_since FROM files WHERE {READ} AND partial = 1
                 ORDER BY path LIMIT ?2"
            ),
            params![workspace_id, limit],
            |r| {
                Ok(langspan_core::PartialFile {
                    path: r.get(0)?,
                    since_ms: r.get::<_, Option<i64>>(1)?.unwrap_or(0).max(0) as u64,
                })
            },
        )?;
        let partial_count: u32 = self.query_one(
            &format!("SELECT count(*) FROM files WHERE {READ} AND partial = 1"),
            [workspace_id],
            |r| r.get(0),
        )?;
        let (scan_too_large, scan_unscanned, languages) = self
            .query_opt(
                "SELECT too_large, unscanned, languages FROM scan_summary WHERE workspace_id = ?1",
                [workspace_id],
                |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )?
            .unwrap_or_default();
        let stored_too_large: u32 = self.query_one(
            "SELECT count(*) FROM unread WHERE workspace_id = ?1 AND reason = 'too_large'",
            [workspace_id],
            |r| r.get(0),
        )?;
        let mut unsupported_languages: Vec<langspan_core::LanguageCount> =
            serde_json::from_str::<BTreeMap<String, u32>>(&languages)
                .unwrap_or_default()
                .into_iter()
                .map(|(extension, files)| langspan_core::LanguageCount { extension, files })
                .collect();
        unsupported_languages.sort_by(|a, b| {
            b.files
                .cmp(&a.files)
                .then_with(|| a.extension.cmp(&b.extension))
        });
        Ok(langspan_core::BlindSpots {
            partial,
            never_clean,
            waiting,
            too_large,
            unscanned,
            unsupported_languages,
            totals: langspan_core::BlindTotals {
                partial: partial_count,
                never_clean: never_clean_count,
                waiting: waiting_count,
                too_large: too_large_count
                    .saturating_sub(stored_too_large)
                    .saturating_add(scan_too_large),
                unscanned: scan_unscanned,
            },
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

    /// Definitions of `name` in `path`, in line order, at most `limit`.
    pub(crate) fn symbols_at(
        &self,
        workspace_id: &str,
        path: &str,
        name: &str,
        limit: u32,
    ) -> Result<Vec<SymbolRef>, Failure> {
        self.query_all(
            &format!("{SYMBOL_SELECT} WHERE s.workspace_id = ?1 AND s.path = ?2 AND s.name = ?3 ORDER BY s.line LIMIT ?4"),
            params![workspace_id, path, name, limit],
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

    /// Populate body digest, callees within its lines, and outside call sites
    /// for one definition. All by name; nothing is resolved.
    pub fn add_detail(&self, workspace_id: &str, symbol: &mut SymbolRef) -> Result<(), Failure> {
        let (path, line, end) = (&symbol.path, symbol.line, symbol.end_line);
        symbol.body_digest = self.query_opt(
            "SELECT body_digest FROM symbols WHERE workspace_id = ?1 AND path = ?2
             AND line = ?3 AND end_line = ?4 AND name = ?5 AND kind = ?6",
            params![workspace_id, path, line, end, symbol.name, symbol.kind],
            |r| r.get(0),
        )?;
        let calls = self.query_all(
            "SELECT callee, count(*), min(line) FROM calls
             WHERE workspace_id = ?1 AND path = ?2 AND line BETWEEN ?3 AND ?4
             GROUP BY callee ORDER BY min(line), callee LIMIT ?5",
            params![
                workspace_id,
                path,
                line,
                end,
                langspan_core::MAX_SYMBOL_CALLS
            ],
            |r| {
                Ok(langspan_core::CallCount {
                    name: r.get(0)?,
                    count: r.get(1)?,
                    line: r.get(2)?,
                })
            },
        )?;
        const OUTSIDE: &str = "FROM calls WHERE workspace_id = ?1 AND callee = ?5
             AND NOT (path = ?2 AND line BETWEEN ?3 AND ?4)";
        let count: u32 = self.query_one(
            &format!("SELECT count(*) {OUTSIDE}"),
            params![workspace_id, path, line, end, symbol.name],
            |r| r.get(0),
        )?;
        let sites = self.query_all(
            &format!("SELECT path, line {OUTSIDE} ORDER BY path, line LIMIT ?6"),
            params![
                workspace_id,
                path,
                line,
                end,
                symbol.name,
                langspan_core::MAX_CALLER_SITES
            ],
            |r| {
                Ok(format!(
                    "{}:{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?
                ))
            },
        )?;
        symbol.calls = Some(calls);
        symbol.callers = Some(langspan_core::Callers { count, sites });
        Ok(())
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

    /// Outline of `path` at `digest` (roadmap A11): total definitions and the
    /// `limit` largest by line span, returned in line order. `None` when not
    /// cleanly indexed at `digest`.
    pub fn outline(
        &self,
        workspace_id: &str,
        path: &str,
        digest: &str,
        limit: u32,
    ) -> Result<Option<(u32, Vec<SymbolRef>)>, Failure> {
        let whole: bool = self.query_one(
            "SELECT count(*) > 0 FROM files WHERE workspace_id = ?1 AND path = ?2
             AND digest = ?3 AND partial = 0",
            params![workspace_id, path, digest],
            |r| r.get(0),
        )?;
        if !whole {
            return Ok(None);
        }
        let total: u32 = self.query_one(
            "SELECT count(*) FROM symbols WHERE workspace_id = ?1 AND path = ?2",
            params![workspace_id, path],
            |r| r.get(0),
        )?;
        let mut symbols: Vec<SymbolRef> = self.query_all(
            &format!(
                "{SYMBOL_SELECT} WHERE s.workspace_id = ?1 AND s.path = ?2
                 ORDER BY s.end_line - s.line DESC, s.line, s.end_line LIMIT ?3"
            ),
            params![workspace_id, path, limit],
            symbol_row,
        )?;
        symbols.sort_by_key(|s| (s.line, s.end_line));
        Ok(Some((total, symbols)))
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

    /// Mentions of `name`. `except` leaves one file out.
    pub(crate) fn references(
        &self,
        workspace_id: &str,
        name: &str,
        except: Option<&str>,
        limit: u32,
    ) -> Result<Vec<NameRef>, Failure> {
        self.query_all(
            "SELECT r.path, r.name, r.line, f.digest FROM refs r
             JOIN files f ON f.workspace_id = r.workspace_id AND f.path = r.path
             WHERE r.workspace_id = ?1 AND r.name = ?2 AND r.path != ?3
             ORDER BY r.path, r.line LIMIT ?4",
            params![workspace_id, name, except.unwrap_or(""), limit + 1],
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
            "SELECT DISTINCT path FROM refs WHERE workspace_id = ?1 AND name = ?2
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
            "SELECT path, count(*) AS mentions FROM refs WHERE workspace_id = ?1 AND name = ?2
             GROUP BY path ORDER BY mentions DESC, path LIMIT ?3",
            params![workspace_id, name, langspan_core::RANK_CANDIDATES],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let listed: Vec<(String, u32)> = self.query_all(
            "SELECT path, count(*) FROM refs WHERE workspace_id = ?1 AND name = ?2
             AND path IN (SELECT value FROM json_each(?3)) GROUP BY path",
            params![workspace_id, name, serde_json::to_string(paths)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        files.extend(listed);
        let total = self.query_one(
            "SELECT count(DISTINCT path) FROM refs WHERE workspace_id = ?1 AND name = ?2",
            params![workspace_id, name],
            |r| r.get(0),
        )?;
        Ok((files.into_iter().collect(), total))
    }

    /// What `path` exports, and where else those names are mentioned.
    pub fn impact(
        &self,
        workspace_id: &str,
        path: &str,
        limit: u32,
    ) -> Result<(Vec<SymbolRef>, Vec<NameRef>), Failure> {
        let symbols = self.symbols_where(
            "s.path = ?2 AND s.exported = 1",
            workspace_id,
            path,
            limit + 1,
        )?;
        let mut names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        let mut references = Vec::new();
        for name in names {
            let room = (limit + 1).saturating_sub(references.len() as u32);
            if room == 0 {
                break;
            }
            references.extend(self.references(workspace_id, name, Some(path), room - 1)?);
        }
        Ok((symbols, references))
    }

    /// Files reached from `path` level by level up to `depth` (roadmap D2),
    /// bounded by `MAX_RESULTS`, `NAMES_PER_LEVEL` and `deadline`.
    pub fn impact_levels(
        &self,
        workspace_id: &str,
        path: &str,
        depth: u32,
        deadline: Instant,
    ) -> Result<Vec<langspan_core::ImpactLevel>, Failure> {
        let limit = MAX_RESULTS as usize;
        let mut seen = BTreeSet::from([path.to_owned()]);
        let mut frontier = vec![path.to_owned()];
        let mut levels = Vec::new();
        for level in 1..=depth {
            let mut files: Vec<langspan_core::ImpactFile> = Vec::new();
            let (mut truncated, mut late) = (false, false);
            let mut expanded = BTreeSet::new();
            'level: for from in &frontier {
                for name in self.exported_names(workspace_id, from)? {
                    if expanded.contains(&name) {
                        continue;
                    }
                    if expanded.len() == NAMES_PER_LEVEL {
                        truncated = true;
                        break 'level;
                    }
                    if Instant::now() >= deadline {
                        (truncated, late) = (true, true);
                        break 'level;
                    }
                    let mentions = self.mentioned_in(workspace_id, &name, MAX_RESULTS)?;
                    truncated |= mentions.len() > limit;
                    for mention in mentions.into_iter().take(limit) {
                        if seen.contains(&mention) {
                            continue;
                        }
                        if seen.len() > limit {
                            truncated = true;
                            break 'level;
                        }
                        seen.insert(mention.clone());
                        files.push(langspan_core::ImpactFile {
                            path: mention,
                            via: name.clone(),
                            from: from.clone(),
                        });
                    }
                    expanded.insert(name);
                }
            }
            frontier = files.iter().map(|f| f.path.clone()).collect();
            levels.push(langspan_core::ImpactLevel {
                level,
                files,
                truncated,
            });
            if late {
                break;
            }
        }
        Ok(levels)
    }

    /// Shortest call chains from `from` to `to`, at most `max_hops` calls
    /// (roadmap D3), bounded by `max_edges` and `deadline`.
    pub fn symbol_paths(
        &self,
        workspace_id: &str,
        (from, to): (&str, &str),
        max_hops: u32,
        max_edges: u32,
        deadline: Instant,
    ) -> Result<(Vec<langspan_core::SymbolPath>, u32, bool), Failure> {
        self.symbol_paths_by(workspace_id, (from, to), max_hops, max_edges, || {
            Instant::now() >= deadline
        })
    }

    /// `symbol_paths`, with `late` saying whether the deadline has passed.
    pub(super) fn symbol_paths_by(
        &self,
        workspace_id: &str,
        (from, to): (&str, &str),
        max_hops: u32,
        max_edges: u32,
        mut late: impl FnMut() -> bool,
    ) -> Result<(Vec<langspan_core::SymbolPath>, u32, bool), Failure> {
        let mut search = PathSearch::default();
        let starts = self.definitions(workspace_id, from, None, MAX_RESULTS + 1)?;
        search.truncated = starts.len() > MAX_RESULTS as usize;
        search.start_ambiguous = starts.len() > 1;
        let mut frontier: Vec<usize> = starts
            .into_iter()
            .take(MAX_RESULTS as usize)
            .map(|def| search.reach(def, 0, None))
            .collect();
        let mut imports: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let (mut edges, mut stopped) = (0u32, false);
        let mut found = Vec::new();
        for hop in 0..=max_hops {
            found = frontier
                .iter()
                .copied()
                .filter(|&n| search.nodes.get(n).is_some_and(|e| e.def.name == to))
                .collect();
            if !found.is_empty() || hop == max_hops || stopped {
                break;
            }
            let mut next = Vec::new();
            'expand: for &node in &frontier {
                if late() {
                    (search.truncated, stopped) = (true, true);
                    break;
                }
                let Some(at) = search.nodes.get(node).map(|e| e.def.clone()) else {
                    continue;
                };
                if !imports.contains_key(&at.path) {
                    imports.insert(
                        at.path.clone(),
                        self.resolved_imports(workspace_id, &at.path)?,
                    );
                }
                for (callee, line) in self.callees(workspace_id, &at)? {
                    if edges >= max_edges || late() {
                        (search.truncated, stopped) = (true, true);
                        break 'expand;
                    }
                    let room = max_edges - edges;
                    let by_path = match imports.get(&at.path) {
                        Some(imported) => self.definitions(
                            workspace_id,
                            &callee,
                            Some(imported),
                            MAX_RESULTS + 1,
                        )?,
                        None => Vec::new(),
                    };
                    let (mut reached, resolution) = if by_path.is_empty() {
                        (
                            self.definitions(workspace_id, &callee, None, MAX_RESULTS + 1)?,
                            "name",
                        )
                    } else {
                        (by_path, "path")
                    };
                    let ambiguous = reached.len() > 1;
                    let cap = room.min(MAX_RESULTS) as usize;
                    if reached.len() > cap {
                        reached.truncate(cap);
                        search.truncated = true;
                    }
                    edges += u32::try_from(reached.len()).unwrap_or(u32::MAX).max(1);
                    for def in reached {
                        let via = Via {
                            from: node,
                            line,
                            resolution,
                            ambiguous,
                        };
                        if let Some(new) = search.reach_by(def, hop + 1, via) {
                            next.push(new);
                        }
                    }
                }
            }
            frontier = next;
        }
        let (paths, more) = search.chains(&found, langspan_core::MAX_PATHS);
        Ok((paths, edges, search.truncated || more))
    }

    /// Callable definitions named `name` (functions, methods, types), optionally
    /// restricted to `paths`, in path and line order, at most `limit`.
    fn definitions(
        &self,
        workspace_id: &str,
        name: &str,
        paths: Option<&BTreeSet<String>>,
        limit: u32,
    ) -> Result<Vec<Definition>, Failure> {
        let filter = match paths {
            Some(set) if set.is_empty() => return Ok(Vec::new()),
            Some(set) => Some(serde_json::to_string(set)?),
            None => None,
        };
        let sql = if filter.is_some() {
            "SELECT path, line, end_line, name FROM symbols
             WHERE workspace_id = ?1 AND name = ?2 AND kind IN ('function', 'method', 'type')
               AND path IN (SELECT value FROM json_each(?3))
             ORDER BY +path, line LIMIT ?4"
        } else {
            "SELECT path, line, end_line, name FROM symbols
             WHERE workspace_id = ?1 AND name = ?2 AND kind IN ('function', 'method', 'type')
               AND ?3 IS NULL
             ORDER BY +path, line LIMIT ?4"
        };
        self.query_all(sql, params![workspace_id, name, filter, limit], |r| {
            Ok(Definition {
                path: r.get(0)?,
                line: r.get(1)?,
                end_line: r.get(2)?,
                name: r.get(3)?,
            })
        })
    }

    /// Callees within `def`'s lines, each with its first call's line.
    fn callees(&self, workspace_id: &str, def: &Definition) -> Result<Vec<(String, u32)>, Failure> {
        self.query_all(
            "SELECT callee, min(line) FROM calls
             WHERE workspace_id = ?1 AND path = ?2 AND line BETWEEN ?3 AND ?4
             GROUP BY callee ORDER BY min(line), callee",
            params![workspace_id, def.path, def.line, def.end_line],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Workspace files named by `path`'s imports (`langspan_graph::resolve_import`).
    fn resolved_imports(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<BTreeSet<String>, Failure> {
        let targets: Vec<String> = self.query_all(
            "SELECT target FROM imports WHERE workspace_id = ?1 AND path = ?2",
            params![workspace_id, path],
            |r| r.get(0),
        )?;
        let mut exists = self
            .connection
            .prepare_cached("SELECT 1 FROM files WHERE workspace_id = ?1 AND path = ?2")?;
        let mut resolved = BTreeSet::new();
        let mut failed = None;
        for target in targets {
            resolved.extend(langspan_graph::resolve_import(path, &target, |candidate| {
                exists
                    .exists(params![workspace_id, candidate])
                    .unwrap_or_else(|err| {
                        failed.get_or_insert(err);
                        false
                    })
            }));
        }
        match failed {
            Some(error) => Err(error.into()),
            None => Ok(resolved),
        }
    }

    /// Workspace areas at `depth` and import/unique-call edges between them (roadmap D3).
    pub(crate) fn map(
        &self,
        workspace_id: &str,
        depth: u32,
    ) -> Result<
        (
            Vec<langspan_core::MapArea>,
            Vec<langspan_core::MapEdge>,
            bool,
        ),
        Failure,
    > {
        let files: BTreeSet<String> = self.query_all(
            "SELECT path FROM files WHERE workspace_id = ?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        let exported: BTreeMap<String, u32> = self.query_all(
            "SELECT path, count(*) FROM symbols WHERE workspace_id = ?1 AND exported = 1 GROUP BY path",
            [workspace_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut areas: BTreeMap<String, langspan_core::MapArea> = BTreeMap::new();
        for path in &files {
            let area = areas.entry(map_area(path, depth)).or_default();
            area.files += 1;
            area.exported += exported.get(path).copied().unwrap_or(0);
            if let Some(lang) = Language::for_path(path).map(Language::name)
                && !area.languages.iter().any(|known| known == lang)
            {
                area.languages.push(lang.into());
                area.languages.sort();
            }
        }
        let mut counts: BTreeMap<(String, String, &str), u32> = BTreeMap::new();
        let mut count = |from: &str, to: &str, kind, n: u32| {
            let (from, to) = (map_area(from, depth), map_area(to, depth));
            if from != to {
                *counts.entry((from, to, kind)).or_default() += n;
            }
        };
        let imports: Vec<(String, String)> = self.query_all(
            "SELECT path, target FROM imports WHERE workspace_id = ?1
             ORDER BY path, line, target LIMIT ?2",
            params![workspace_id, MAP_ROWS + 1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut truncated = imports.len() > MAP_ROWS as usize;
        for (path, target) in imports.iter().take(MAP_ROWS as usize) {
            if let Some(to) = langspan_graph::resolve_import(path, target, |c| files.contains(c)) {
                count(path, &to, "imports", 1);
            }
        }
        let calls: Vec<(String, String, u32)> = self.query_all(
            "SELECT c.path, s.path, count(*)
             FROM (SELECT path, callee FROM calls WHERE workspace_id = ?1
                   ORDER BY path, line LIMIT ?2) c
             JOIN (SELECT name, min(path) AS path FROM symbols WHERE workspace_id = ?1
                   AND kind IN ('function', 'method', 'type')
                   GROUP BY name HAVING count(*) = 1) s ON s.name = c.callee
             GROUP BY c.path, s.path",
            params![workspace_id, MAP_ROWS],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        for (from, to, n) in &calls {
            count(from, to, "calls", *n);
        }
        truncated |= self.query_one(
            "SELECT count(*) > ?2 FROM (SELECT 1 FROM calls WHERE workspace_id = ?1 LIMIT ?2 + 1)",
            params![workspace_id, MAP_ROWS],
            |r| r.get::<_, bool>(0),
        )?;
        let mut edges: Vec<langspan_core::MapEdge> = counts
            .into_iter()
            .map(|((from, to, kind), count)| langspan_core::MapEdge {
                from,
                to,
                kind: kind.into(),
                resolution: if kind == "imports" { "path" } else { "name" }.into(),
                count,
            })
            .collect();
        edges.sort_by(|a, b| {
            (b.count, &a.from, &a.to, &a.kind).cmp(&(a.count, &b.from, &b.to, &b.kind))
        });
        truncated |= areas.len() > langspan_core::MAX_MAP_AREAS
            || edges.len() > langspan_core::MAX_MAP_EDGES;
        edges.truncate(langspan_core::MAX_MAP_EDGES);
        let areas = areas
            .into_iter()
            .take(langspan_core::MAX_MAP_AREAS)
            .map(|(path, area)| langspan_core::MapArea { path, ..area })
            .collect();
        Ok((areas, edges, truncated))
    }

    fn exported_names(&self, workspace_id: &str, path: &str) -> Result<Vec<String>, Failure> {
        self.query_all(
            "SELECT DISTINCT +name FROM symbols WHERE workspace_id = ?1 AND path = ?2
             AND exported = 1 ORDER BY +name",
            params![workspace_id, path],
            |r| r.get(0),
        )
    }
}

/// Exported names one `impact_levels` level expands at most.
pub const NAMES_PER_LEVEL: usize = 50;

/// Import rows, and call rows, one `map` reads at most.
pub const MAP_ROWS: u32 = 200_000;

/// Area of `path` at `depth` in a `map`: its module path cut to `depth + 1`
/// parts, or `.` for root.
pub(super) fn map_area(path: &str, depth: u32) -> String {
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let file = parts.pop().unwrap_or_default();
    let stem = file
        .strip_suffix(".d.ts")
        .or_else(|| file.rsplit_once('.').map(|(s, _)| s))
        .unwrap_or(file);
    let by_directory = match Language::for_path(path) {
        Some(Language::Go) => true,
        Some(Language::Rust) => matches!(stem, "mod" | "lib" | "main"),
        Some(Language::TypeScript | Language::Tsx) => stem == "index",
        Some(Language::Python) => stem == "__init__",
        _ => false,
    };
    if !by_directory && !stem.is_empty() {
        parts.push(stem);
    }
    parts.truncate(depth as usize + 1);
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Definition {
    path: String,
    line: u32,
    end_line: u32,
    name: String,
}

#[derive(Debug, Clone, Copy)]
struct Via {
    from: usize,
    line: u32,
    resolution: &'static str,
    ambiguous: bool,
}

struct SearchNode {
    def: Definition,
    hop: u32,
    vias: Vec<Via>,
}

#[derive(Default)]
struct PathSearch {
    nodes: Vec<SearchNode>,
    index: BTreeMap<Definition, usize>,
    start_ambiguous: bool,
    truncated: bool,
}

impl PathSearch {
    fn reach(&mut self, def: Definition, hop: u32, via: Option<Via>) -> usize {
        let node = self.nodes.len();
        self.index.insert(def.clone(), node);
        self.nodes.push(SearchNode {
            def,
            hop,
            vias: via.into_iter().collect(),
        });
        node
    }

    fn reach_by(&mut self, def: Definition, hop: u32, via: Via) -> Option<usize> {
        match self.index.get(&def).copied() {
            None => Some(self.reach(def, hop, Some(via))),
            Some(node) => {
                if let Some(entry) = self.nodes.get_mut(node)
                    && entry.hop == hop
                {
                    entry.vias.push(via);
                }
                None
            }
        }
    }

    fn chains(&self, targets: &[usize], limit: usize) -> (Vec<langspan_core::SymbolPath>, bool) {
        let mut found: Vec<Vec<(usize, Option<Via>)>> = Vec::new();
        let mut stack: Vec<Vec<(usize, Option<Via>)>> = targets
            .iter()
            .rev()
            .map(|&node| vec![(node, None)])
            .collect();
        while let Some(chain) = stack.pop() {
            if found.len() > limit {
                break;
            }
            let Some(entry) = chain.last().and_then(|&(n, _)| self.nodes.get(n)) else {
                continue;
            };
            if entry.hop == 0 {
                found.push(chain);
                continue;
            }
            for via in entry.vias.iter().rev() {
                let mut longer = chain.clone();
                if let Some(last) = longer.last_mut() {
                    last.1 = Some(*via);
                }
                longer.push((via.from, None));
                stack.push(longer);
            }
        }
        let more = found.len() > limit;
        let mut paths: Vec<langspan_core::SymbolPath> = found
            .into_iter()
            .map(|mut chain| {
                chain.reverse();
                self.chain(&chain)
            })
            .collect();
        paths.sort_by(|a, b| {
            a.steps
                .iter()
                .map(|s| (&s.path, s.line, &s.name))
                .cmp(b.steps.iter().map(|s| (&s.path, s.line, &s.name)))
        });
        paths.truncate(limit);
        (paths, more)
    }

    fn chain(&self, chain: &[(usize, Option<Via>)]) -> langspan_core::SymbolPath {
        let mut steps = Vec::new();
        for (i, &(node, via)) in chain.iter().enumerate() {
            let Some(entry) = self.nodes.get(node) else {
                continue;
            };
            let def = &entry.def;
            let (resolution, ambiguous) = match via {
                Some(v) => (v.resolution, v.ambiguous),
                None => ("name", self.start_ambiguous),
            };
            let (line, edge, callee) = match chain.get(i + 1) {
                Some(&(next, Some(into))) => (
                    into.line,
                    "calls",
                    self.nodes.get(next).map(|n| n.def.name.clone()),
                ),
                _ => (def.line, "defines", None),
            };
            steps.push(langspan_core::PathStep {
                path: def.path.clone(),
                line,
                name: def.name.clone(),
                edge: edge.into(),
                callee,
                resolution: resolution.into(),
                ambiguous,
            });
        }
        langspan_core::SymbolPath {
            ambiguous: steps.iter().any(|s| s.ambiguous),
            steps,
        }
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

/// Check records a detailed lookup compares, newest conclusive first.
pub const LAST_CHECK_RECORDS: usize = 8;

/// For each of `files` (path to indexed digest), the newest conclusive check
/// record whose tree holds those exact raw Git blob bytes at that path.
pub fn last_checks(
    root: &Path,
    files: &BTreeMap<String, String>,
    records: &[langspan_core::CheckRecord],
    deadline: Instant,
) -> BTreeMap<String, langspan_core::LastCheck> {
    use langspan_core::CheckResult;
    let blobs: BTreeMap<&str, [Option<String>; 2]> = files
        .iter()
        .take_while(|_| Instant::now() < deadline)
        .filter_map(|(path, digest)| {
            let bytes = read_exact_version(root, path, digest, MAX_SOURCE_BYTES)?;
            let id = |len| crate::git::observer::blob_id(&bytes, len);
            Some((path.as_str(), [id(40), id(64)]))
        })
        .collect();
    let mut found = BTreeMap::new();
    let conclusive = records.iter().filter_map(|r| match r.result {
        CheckResult::Passed {} => Some((r, "passed")),
        CheckResult::Failed { .. } => Some((r, "failed")),
        CheckResult::Inconclusive {} => None,
    });
    for (record, result) in conclusive.take(LAST_CHECK_RECORDS) {
        let tree = record.tree_oid.as_str();
        let pending: Vec<&str> = blobs
            .keys()
            .copied()
            .filter(|p| !found.contains_key(*p))
            .collect();
        if pending.is_empty() || Instant::now() >= deadline {
            break;
        }
        let format = match tree.len() {
            40 => 0,
            64 => 1,
            _ => continue,
        };
        if !tree.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let mut args = vec![
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "-z",
            tree,
            "--",
        ];
        args.extend(&pending);
        let Ok(listing) = crate::git::output(root, &args, deadline, 1 << 20) else {
            continue;
        };
        for entry in listing.split(|&b| b == 0) {
            let entry = String::from_utf8_lossy(entry);
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            let (Some(_), Some("blob"), Some(oid)) = (meta.next(), meta.next(), meta.next()) else {
                continue;
            };
            let matches = blobs
                .get(path)
                .and_then(|ids| ids.get(format))
                .is_some_and(|id| id.as_deref() == Some(oid));
            if matches && !found.contains_key(path) {
                found.insert(
                    path.to_owned(),
                    langspan_core::LastCheck {
                        name: record.name.clone(),
                        result: result.into(),
                        tree: tree.into(),
                    },
                );
            }
        }
    }
    found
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
            .execute(
                "INSERT INTO refs(workspace_id, path, name, line) VALUES ('w', 'a.rs', 'foo', 1), ('w', 'b.rs', 'foo', 2)",
                [],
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
