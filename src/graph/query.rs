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
        among: &langspan_core::Concern<'_>,
    ) -> Result<langspan_core::Mentioned, Failure> {
        if !self.indexed_as(&of.workspace_id, &of.root, of.revision)? {
            return Ok(langspan_core::Mentioned::new());
        }
        let most = langspan_core::MENTIONED_FILES;
        let used = self.uses_among(&of.workspace_id, names, among, most)?;
        let files = |used: Mentions| used.into_iter().map(|(path, _)| path).collect();
        Ok((used.into_iter())
            .map(|(name, used)| (name, files(used)))
            .collect())
    }

    /// For each of `names`, the first `most` of the files `among` that mention it and how
    /// often, asked by turns from the files and the names: the side with less ends it.
    fn uses_among(
        &self,
        workspace_id: &str,
        names: &BTreeSet<String>,
        among: &langspan_core::Concern<'_>,
        most: usize,
    ) -> Result<BTreeMap<String, Mentions>, Failure> {
        let (mut paths, mut open) = (among.paths().peekable(), names.clone());
        let mut found = BTreeMap::<String, Mentions>::new();
        let mut turn = 1024;
        while paths.peek().is_some() && !open.is_empty() {
            let next: Vec<&String> = paths.by_ref().take(turn).collect();
            let rows: Vec<(String, String, u32)> = self.query_all(
                "SELECT m.name, f.path, (SELECT json_array_length(lines) FROM mentions
                        WHERE name = m.name AND project = m.project AND content = m.content)
                 FROM json_each(?3) d
                 CROSS JOIN files f ON f.workspace_id = ?1 AND f.path = d.value
                 CROSS JOIN mentions m INDEXED BY mentions_by_content ON m.content = f.content
                 WHERE +m.name IN (SELECT value FROM json_each(?2))",
                params![
                    workspace_id,
                    serde_json::to_string(&open)?,
                    serde_json::to_string(&next)?
                ],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            for (name, path, times) in rows {
                found.entry(name).or_default().push((path, times));
            }
            open.retain(|name| found.get(name).is_none_or(|used| used.len() < most));
            if paths.peek().is_none() {
                break;
            }
            let rows = turn / open.len().max(1);
            let asked = if rows > 0 {
                std::mem::take(&mut open)
            } else {
                BTreeSet::new()
            };
            for name in asked {
                let mut used: Mentions = self.query_all(
                    "SELECT path, json_array_length(lines) FROM mentioned
                     WHERE workspace_id = ?1 AND name = ?2 LIMIT ?3",
                    params![workspace_id, name, rows as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                if used.len() == rows {
                    open.insert(name);
                    continue;
                }
                used.retain(|(path, _)| among.contains(path));
                found.insert(name, used);
            }
            turn *= 4;
        }
        found.retain(|_, used| !used.is_empty());
        for used in found.values_mut() {
            used.sort_unstable();
            used.truncate(most);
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

    pub(crate) fn files_mentioning(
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
        inputs: &langspan_core::RankInputs<'_>,
    ) -> Result<(Vec<SymbolRef>, u32), Failure> {
        let mut found = self.symbol(
            workspace_id,
            name,
            langspan_core::RANK_CANDIDATES.saturating_sub(1),
        )?;
        let defining: Vec<String> = self.query_all(
            "SELECT DISTINCT path FROM defined WHERE workspace_id = ?1 AND name = ?2",
            [workspace_id, name],
            |r| r.get(0),
        )?;
        let of = |wanted: &dyn Fn(&str) -> bool| -> Vec<&String> {
            defining.iter().filter(|path| wanted(path)).collect()
        };
        let own = of(&|path| inputs.own(path).is_some());
        let peers = of(&|path| inputs.peers.contains_key(path));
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

    /// The top `RANK_CANDIDATES` files mentioning `name` and those of `among`, each with
    /// how often, and their total; of a widely mentioned name only those of `among`.
    pub(crate) fn mention_counts(
        &self,
        workspace_id: &str,
        name: &str,
        among: &langspan_core::Concern<'_>,
    ) -> Result<(Mentions, Option<u32>), Failure> {
        if self.mentioned_widely(workspace_id, name)? {
            let name = BTreeSet::from([name.to_owned()]);
            let mut used = self.uses_among(workspace_id, &name, among, usize::MAX)?;
            return Ok((used.pop_first().unwrap_or_default().1, None));
        }
        let mut files: Mentions = self.query_all(
            "SELECT path, json_array_length(lines) AS mentions FROM mentioned
             WHERE workspace_id = ?1 AND name = ?2 ORDER BY mentions DESC, path",
            [workspace_id, name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let total = u32::try_from(files.len()).unwrap_or(u32::MAX);
        let mut place = 0;
        files.retain(|(path, _)| {
            place += 1;
            place <= langspan_core::RANK_CANDIDATES || among.contains(path)
        });
        files.sort_unstable();
        Ok((files, Some(total)))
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
    use crate::ids::registration::Registration;
    use crate::store::work::{Work, counted, take};
    use std::collections::BTreeSet;

    /// Of the `asked` files, those that mention one of `names` that `using` files each
    /// mention, and the work that took.
    fn asked_among(names: usize, using: usize, asked: &BTreeSet<String>) -> (Vec<String>, Work) {
        let name = format!("{}-{names}-{using}-{}", std::process::id(), asked.len());
        let dir = std::env::temp_dir().join(format!("ls-graph-among-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("graph.sqlite3");
        let index = Index::open(&db).unwrap();
        let rows = format!(
            "WITH RECURSIVE n(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < {using})"
        );
        index
            .connection
            .execute_batch(
                &format!(
                    "INSERT INTO files(workspace_id, path, scan_digest, content)
                    {rows} SELECT 'w', printf('f%05d.rs', n), '', n FROM n;
                 INSERT INTO files(workspace_id, path, scan_digest, content)
                    VALUES ('w', 'other.rs', '', 100000);
                 INSERT INTO mentions {rows}
                    SELECT 'foo' || value, 1, n, '[1]' FROM n, json_each(?1);
                 INSERT INTO roots VALUES ('w', '/w', 0, 1);"
                )
                .replace("?1", &format!("'{:?}'", (0..names).collect::<Vec<_>>())),
            )
            .unwrap();
        let index = Index::open_reader(&db)
            .unwrap()
            .read_through(|connection| counted(connection, &db));
        let mut named: BTreeSet<String> = (0..names).map(|n| format!("foo{n}")).collect();
        named.insert("bar".into());
        let mut of = Registration {
            workspace_id: "w".into(),
            root: "/w".into(),
            revision: 0,
        };
        take(&db);
        let among = asked.clone().into();
        let found = index.mentioned_among(&of, &named, &among).unwrap();
        let work = take(&db);
        of.revision = 1;
        assert!((index.mentioned_among(&of, &named, &among).unwrap()).is_empty());
        drop(index);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!([0, names].contains(&found.len()), "{found:?}");
        let files: BTreeSet<_> = found.into_values().collect();
        assert!(files.len() < 2, "each name has the same uses: {files:?}");
        (files.into_iter().flatten().collect(), work)
    }

    fn files(numbers: impl Iterator<Item = usize>) -> BTreeSet<String> {
        numbers.map(|n| format!("f{n:05}.rs")).collect()
    }

    #[test]
    fn the_first_nine_asked_files_that_mention_a_name_are_found_however_many_use_it() {
        for using in [5, 20, 300, 2_000] {
            for step in [1, 7, 150] {
                let mut asked = files((1..4_000).step_by(step));
                asked.extend((0..500).map(|n| format!("a{n}.rs")));
                asked.insert("other.rs".into());
                let expected: Vec<String> = files((1..=using).step_by(step))
                    .into_iter()
                    .take(9)
                    .collect();
                assert_eq!(asked_among(1, using, &asked).0, expected, "{using} {step}");
            }
        }
    }

    #[test]
    fn one_asked_file_costs_the_same_however_many_use_the_name() {
        let one = BTreeSet::from(["other.rs".to_owned()]);
        let (found, work) = asked_among(1, 20, &one);
        assert!(found.is_empty());
        assert_eq!(asked_among(1, 200, &one).1.steps, work.steps);
        assert_eq!(asked_among(1, 2_000, &one).1.steps, work.steps);
    }

    #[test]
    fn many_widely_used_names_walk_the_asked_files_once_together() {
        let mut asked: BTreeSet<String> = (0..2_000).map(|n| format!("a{n}.rs")).collect();
        asked.insert("f00300.rs".into());
        let (found, one) = asked_among(1, 300, &asked);
        assert_eq!(found, ["f00300.rs"]);
        let (found, forty) = asked_among(40, 300, &asked);
        assert_eq!(found, ["f00300.rs"]);
        let [one, forty] = [one, forty].map(|work| work.steps.values().sum::<u64>());
        assert!(
            0 < one && forty < 3 * one,
            "{one} for one name, {forty} for forty"
        );
    }

    #[test]
    fn a_name_costs_the_same_however_many_files_are_asked_about() {
        let unread = |n: usize| (0..n).map(|n| format!("a{n}.rs")).collect();
        for using in [3, 300] {
            let work = asked_among(1, using, &unread(5_000)).1;
            assert_eq!(
                asked_among(1, using, &unread(50_000)).1.steps,
                work.steps,
                "{using}"
            );
        }
    }
}
