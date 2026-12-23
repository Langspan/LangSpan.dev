//! The head graph: each changed file's exported symbols compared with
//! its version at `HEAD` (roadmap C7), and the bounded retries of reads
//! that may pass later.

use super::write::delete_for_path;
use super::*;
use crate::git::oid::Oid;
use langspan_graph::{Change, FileGraph, Language, MAX_SOURCE_BYTES, SymbolKind};
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// Versions at `HEAD` read from Git in one pass, each by its own process.
const BLOBS_PER_PASS: usize = 200;

type InflightEntry = (String, &'static str, String, Option<String>, bool);

impl Index {
    /// Bring the workspace's in-flight set up to the scan (roadmap C7): for
    /// each file that differs from `HEAD` and is indexed at its scanned
    /// content, the exported symbols that `HEAD` lacks or has with another
    /// signature. Reads at most `BLOBS_PER_PASS` blobs from Git and stops at
    /// `deadline`. Returns whether nothing was left to compare or retry when
    /// it began.
    pub(super) fn update_inflight(
        &mut self,
        workspace_id: &str,
        root: &Path,
        scan: &ScanView,
        pass: i64,
        deadline: Instant,
    ) -> Result<bool, Failure> {
        let compared: BTreeMap<String, (String, Option<String>)> = self.query_all(
            "SELECT path, digest, head_object FROM inflight_files WHERE workspace_id = ?1",
            [workspace_id],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))),
        )?;
        let retries = Retries::load(&self.connection, workspace_id, Retries::COMPARE, pass)?;
        let kept = |p: &String| scan.dirty.contains_key(p) || scan.unobserved.contains(p);
        let tx = self.connection.transaction()?;
        for path in compared.keys().filter(|p| !kept(p)) {
            delete_for_path(&tx, &["inflight_files", "inflight"], workspace_id, path)?;
        }
        for path in retries.by_path.keys().filter(|p| !kept(p)) {
            tx.execute(
                "DELETE FROM retries WHERE workspace_id = ?1 AND path = ?2 AND stage = ?3",
                params![workspace_id, path, Retries::COMPARE],
            )?;
        }
        tx.commit()?;

        let mut due = Vec::new();
        for (path, head_object) in &scan.dirty {
            let indexed: Option<(Option<String>, bool)> = self.query_opt(
                "SELECT digest, partial FROM files WHERE workspace_id = ?1 AND path = ?2",
                params![workspace_id, path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let Some((Some(digest), partial)) = indexed else {
                continue;
            };
            if scan.files.get(path) != Some(&digest)
                || compared.get(path) == Some(&(digest.clone(), head_object.clone()))
            {
                continue;
            }
            let version = format!("{digest} {}", head_object.as_deref().unwrap_or("-"));
            due.push((
                (path, head_object, digest, partial, version.clone()),
                path.as_str(),
                version,
            ));
        }

        let settled = retries.exhausted(&due);
        let mut reads = 0;
        for (failures, (path, head_object, digest, partial, version)) in retries.order(due) {
            if Instant::now() >= deadline || reads >= self.files_per_pass.min(BLOBS_PER_PASS) {
                break;
            }
            let inflight = if partial {
                Vec::new()
            } else {
                let head = match head_object {
                    Some(object) => {
                        reads += 1;
                        match head_graph(root, path, object, deadline) {
                            Ok(head) => head,
                            Err(HeadUnread) => {
                                if retries.failed(&self.connection, path, &version, failures)? {
                                    None
                                } else {
                                    continue;
                                }
                            }
                        }
                    }
                    None => Some(FileGraph::default()),
                };
                match head {
                    Some(head) => self.diff_head(workspace_id, path, &head)?,
                    None => Vec::new(),
                }
            };
            let tx = self.connection.transaction()?;
            tx.execute(
                "DELETE FROM inflight WHERE workspace_id = ?1 AND path = ?2",
                params![workspace_id, path],
            )?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO inflight(workspace_id, path, name, kind, signature, renamed_from, fresh)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for (name, kind, sig, renamed_from, fresh) in &inflight {
                insert.execute(params![
                    workspace_id,
                    path,
                    name,
                    kind,
                    sig,
                    renamed_from,
                    fresh
                ])?;
            }
            drop(insert);
            tx.execute(
                "INSERT INTO inflight_files VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(workspace_id, path) DO UPDATE SET digest = excluded.digest,
                    head_object = excluded.head_object",
                params![workspace_id, path, digest, head_object],
            )?;
            tx.execute(
                "DELETE FROM retries WHERE workspace_id = ?1 AND path = ?2 AND stage = ?3",
                params![workspace_id, path, Retries::COMPARE],
            )?;
            tx.commit()?;
        }
        Ok(settled)
    }

    /// Exported symbols indexed for `path` that `head` lacks or exports with a
    /// different token signature, paired with any rename source from `head`
    /// and whether `(name, kind)` is new to `head`.
    fn diff_head(
        &self,
        workspace_id: &str,
        path: &str,
        head: &FileGraph,
    ) -> Result<Vec<InflightEntry>, Failure> {
        let mut exported = BTreeSet::new();
        let mut before = BTreeSet::new();
        for s in head.symbols.iter().filter(|s| s.exported) {
            exported.insert((s.name.as_str(), s.kind));
            before.insert((
                s.name.as_str(),
                s.kind,
                signature_tokens(path, &s.signature),
            ));
        }
        let renamed: BTreeMap<(String, SymbolKind), String> =
            match self.baseline(workspace_id, path)? {
                Some((_, now)) => langspan_graph::diff(head, &now)
                    .into_iter()
                    .filter_map(|c| match c.change {
                        Change::Renamed { to, .. } => Some(((to, c.kind), c.name)),
                        _ => None,
                    })
                    .collect(),
                None => BTreeMap::new(),
            };
        let symbols: Vec<(String, String, String)> = self.query_all(
            "SELECT name, kind, signature FROM symbols
             WHERE workspace_id = ?1 AND path = ?2 AND exported = 1 ORDER BY line",
            params![workspace_id, path],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(symbols
            .into_iter()
            .filter_map(|(name, kind, sig)| {
                let kind = SymbolKind::parse(&kind)?;
                if before.contains(&(name.as_str(), kind, signature_tokens(path, &sig))) {
                    return None;
                }
                let from = renamed.get(&(name.clone(), kind)).cloned();
                let fresh = !exported.contains(&(name.as_str(), kind));
                Some((name, kind.name(), sig, from, fresh))
            })
            .collect())
    }

    /// The workspace's in-flight symbols, in path, name, kind and signature
    /// order, at most `limit`.
    pub(crate) fn inflight(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<InflightRow>, Failure> {
        self.inflight_after(workspace_id, None, limit)
    }

    /// As `inflight`, from the first row after `after` in that order.
    pub(crate) fn inflight_after(
        &self,
        workspace_id: &str,
        after: Option<&InflightRow>,
        limit: usize,
    ) -> Result<Vec<InflightRow>, Failure> {
        let (path, name, kind, signature) = after.map_or((None, None, None, None), |r| {
            (Some(&r.0), Some(&r.1), Some(&r.2), Some(&r.3))
        });
        self.query_all(
            "SELECT path, name, kind, signature, renamed_from FROM inflight WHERE workspace_id = ?1
                AND (?2 IS NULL OR (path, name, kind, signature) > (?2, ?3, ?4, ?5))
             ORDER BY path, name, kind, signature LIMIT ?6",
            params![workspace_id, path, name, kind, signature, limit as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
    }

    /// Whether `name` is defined or mentioned in more than `max_files` distinct
    /// files of `workspace_id` (issue #952, matching #945's prompt-target bound).
    pub(crate) fn name_in_more_than(
        &self,
        workspace_id: &str,
        name: &str,
        max_files: usize,
    ) -> Result<bool, Failure> {
        let limit = i64::try_from(max_files.saturating_add(1)).unwrap_or(i64::MAX);
        let count: i64 = self.query_one(
            "SELECT COUNT(*) FROM (
                 SELECT path FROM symbols INDEXED BY symbols_by_name
                 WHERE workspace_id = ?1 AND name = ?2
                 UNION
                 SELECT path FROM refs WHERE workspace_id = ?1 AND name = ?2
                 LIMIT ?3
             )",
            params![workspace_id, name, limit],
            |r| r.get(0),
        )?;
        Ok(count >= limit)
    }
}

/// The structure of `path`'s blob `object` at `HEAD`, read raw from Git within
/// the parse bound. `None` is terminal for this blob (oversized or partial);
/// `HeadUnread` is retried within `Retries`' bound.
fn head_graph(
    root: &Path,
    path: &str,
    object: &str,
    deadline: Instant,
) -> Result<Option<FileGraph>, HeadUnread> {
    let Some(language) = Language::for_path(path) else {
        return Ok(None);
    };
    if !Oid::is_valid(object) {
        return Ok(None);
    }
    let cat_file = |args: &[&str], limit| {
        let mut cmd = vec![
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "cat-file",
        ];
        cmd.extend(args);
        crate::git::output(root, &cmd, deadline, limit)
    };
    let bytes = match cat_file(&["blob", object], MAX_SOURCE_BYTES) {
        Ok(bytes) => bytes,
        Err(_) => {
            let size = cat_file(&["-s", object], 64).map_err(|_| HeadUnread)?;
            return match String::from_utf8_lossy(&size).trim().parse::<u64>() {
                Ok(n) if n > MAX_SOURCE_BYTES as u64 => Ok(None),
                _ => Err(HeadUnread),
            };
        }
    };
    Ok(langspan_graph::extract(language, &bytes)
        .ok()
        .filter(|g| !g.partial))
}

/// Tokenize a signature of `path`'s language so whitespace between tokens never
/// counts and never joins adjacent words (review comment 4704678366).
pub(super) fn signature_tokens(path: &str, signature: &str) -> Vec<Vec<u8>> {
    use crate::text::source_tokens::{self, Language as Tokens};
    let language = match Language::for_path(path) {
        Some(Language::Rust) => Tokens::Rust,
        Some(Language::Python) => Tokens::Python,
        Some(_) => Tokens::Script,
        None => source_tokens::language(path),
    };
    source_tokens::tokens(signature.as_bytes(), language)
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect()
}

/// One in-flight symbol as the index holds it: `(path, name, kind, signature,
/// renamed_from)`.
pub type InflightRow = (String, String, String, String, Option<String>);

/// Git did not give `head_graph` the blob; retried within `Retries`' bound.
struct HeadUnread;

/// Per-stage transient read failures for one workspace, retried with
/// exponential backoff in passes up to `ATTEMPTS` and ordered after untried
/// versions so failing files never starve healthy ones.
pub(super) struct Retries {
    workspace_id: String,
    stage: &'static str,
    pass: i64,
    by_path: BTreeMap<String, (String, u32, i64)>,
}

impl Retries {
    pub(super) const INDEX: &'static str = "index";
    pub(super) const COMPARE: &'static str = "compare";
    /// Failures after which a version is given up on until it changes (~160 passes).
    pub(super) const ATTEMPTS: u32 = 10;
    const MAX_WAIT: i64 = 32;

    pub(super) fn load(
        connection: &Connection,
        workspace_id: &str,
        stage: &'static str,
        pass: i64,
    ) -> Result<Self, Failure> {
        let by_path = connection
            .prepare_cached(
                "SELECT path, version, failures, next_pass FROM retries
                 WHERE workspace_id = ?1 AND stage = ?2",
            )?
            .query_map(params![workspace_id, stage], |r| {
                Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(Self {
            workspace_id: workspace_id.into(),
            stage,
            pass,
            by_path,
        })
    }

    /// Whether every one of `items` was given up on at its present version, so
    /// no later pass will try one again.
    pub(super) fn exhausted<T>(&self, items: &[(T, &str, String)]) -> bool {
        items.iter().all(|(_, path, version)| {
            self.by_path
                .get(*path)
                .is_some_and(|(failed, failures, _)| {
                    failed == version && *failures >= Self::ATTEMPTS
                })
        })
    }

    /// Untried items first in input order, then due retries with fewest
    /// failures first; waiting or exhausted versions are omitted.
    pub(super) fn order<'a, T>(
        &self,
        items: impl IntoIterator<Item = (T, &'a str, String)>,
    ) -> Vec<(u32, T)> {
        let mut due: Vec<(u32, T)> = items
            .into_iter()
            .filter_map(|(item, path, version)| match self.by_path.get(path) {
                Some((failed, failures, next)) if *failed == version => {
                    (*failures < Self::ATTEMPTS && *next <= self.pass).then_some((*failures, item))
                }
                _ => Some((0, item)),
            })
            .collect();
        due.sort_by_key(|(failures, _)| *failures);
        due
    }

    /// Record one more failure of `version`; returns whether `ATTEMPTS` was reached.
    pub(super) fn failed(
        &self,
        connection: &Connection,
        path: &str,
        version: &str,
        failures: u32,
    ) -> Result<bool, Failure> {
        let failures = failures.saturating_add(1);
        let wait = (1_i64 << failures.min(16).saturating_sub(1)).min(Self::MAX_WAIT);
        self.write(connection, path, version, failures, self.pass + wait)?;
        Ok(failures >= Self::ATTEMPTS)
    }

    /// Mark `version` unreadable until it changes.
    pub(super) fn give_up(
        &self,
        connection: &Connection,
        path: &str,
        version: &str,
    ) -> Result<(), Failure> {
        self.write(connection, path, version, Self::ATTEMPTS, self.pass)
    }

    fn write(
        &self,
        connection: &Connection,
        path: &str,
        version: &str,
        failures: u32,
        next_pass: i64,
    ) -> Result<(), Failure> {
        connection.execute(
            "INSERT INTO retries VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(workspace_id, path, stage) DO UPDATE SET version = excluded.version,
                failures = excluded.failures, next_pass = excluded.next_pass",
            params![
                self.workspace_id,
                path,
                self.stage,
                version,
                failures,
                next_pass
            ],
        )?;
        Ok(())
    }

    /// Clear any retry entry for `path` after a successful read.
    pub(super) fn clear(&self, connection: &Connection, path: &str) -> Result<(), Failure> {
        if self.by_path.contains_key(path) {
            connection.execute(
                "DELETE FROM retries WHERE workspace_id = ?1 AND path = ?2 AND stage = ?3",
                params![self.workspace_id, path, self.stage],
            )?;
        }
        Ok(())
    }
}
