//! The write side of the index: opening it, interface notices, export,
//! import and the scan the indexer reads.

use super::head::Retries;
use super::*;
use langspan_core::InterfaceChange;
use langspan_graph::{Change, FileGraph, Language, MAX_SOURCE_BYTES, Symbol, SymbolKind};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Params, Row, Transaction, params};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Read,
    path::Path,
    time::Instant,
};

const EXTRACTOR: i64 = 1;
const PAGE_BYTES: i64 = 8192;
const CACHE_KIB: i64 = 32 * 1024;
const MANY_FILES: usize = 100;

/// The `retries` stage, under an empty path, of a workspace with a committed pass.
pub(super) const BUILT: &str = "built";
/// Every per-workspace table except `roots`.
pub(super) const WORKSPACE_TABLES: &[&str] = &[
    "files",
    "unread",
    "scan_summary",
    "symbols",
    "refs",
    "imports",
    "baselines",
    "calls",
    "inflight_files",
    "inflight",
    "retries",
    "passes",
];

pub(super) fn delete_for_path(
    tx: &Transaction<'_>,
    tables: &[&str],
    workspace_id: &str,
    path: &str,
) -> Result<(), Failure> {
    for table in tables {
        tx.execute(
            &format!("DELETE FROM {table} WHERE workspace_id = ?1 AND path = ?2"),
            params![workspace_id, path],
        )?;
    }
    Ok(())
}

/// The name a file with no definitions is recorded by when it moves whole
/// (roadmap D7): its file name, cut at a character boundary to 128 bytes,
/// or `file` for a name the core would refuse (control characters).
fn moved_file_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.is_empty() || name.chars().any(char::is_control) {
        return "file".into();
    }
    let end = name.floor_char_boundary(128);
    name.get(..end).unwrap_or(name).to_owned()
}

/// The exported signatures a version gives one name and kind, joined by
/// `" | "` within a notice's 256-byte limit.
fn written(graph: &FileGraph, name: &str, kind: SymbolKind) -> Option<String> {
    let mut signatures: Vec<&str> = graph
        .symbols
        .iter()
        .filter(|s| {
            s.exported
                && s.name == name
                && s.kind == kind
                && !s.signature.chars().any(char::is_control)
        })
        .map(|s| s.signature.as_str())
        .collect();
    signatures.sort_unstable();
    signatures.dedup();
    let mut shown = String::new();
    for sig in signatures {
        let next = if shown.is_empty() {
            sig.to_owned()
        } else {
            format!("{shown} | {sig}")
        };
        if next.len() > 256 {
            break;
        }
        shown = next;
    }
    (!shown.is_empty()).then_some(shown)
}

impl Index {
    pub(super) fn query_all<T, C: FromIterator<T>>(
        &self,
        sql: &str,
        params: impl Params,
        map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<C, Failure> {
        Ok(self
            .connection
            .prepare_cached(sql)?
            .query_map(params, map)?
            .collect::<Result<C, _>>()?)
    }

    pub(super) fn query_one<T>(
        &self,
        sql: &str,
        params: impl Params,
        map: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, Failure> {
        Ok(self
            .connection
            .prepare_cached(sql)?
            .query_row(params, map)?)
    }

    pub(super) fn query_opt<T>(
        &self,
        sql: &str,
        params: impl Params,
        map: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, Failure> {
        Ok(self
            .connection
            .prepare_cached(sql)?
            .query_row(params, map)
            .optional()?)
    }

    /// The single writer. A file from another schema version is discarded
    /// and rebuilt: it holds nothing that cannot be derived again.
    pub fn open(path: &Path) -> Result<Self, Failure> {
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_millis(250))?;
        connection.pragma_update(None, "page_size", PAGE_BYTES)?;
        let _: String = connection.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "journal_size_limit", 64 * 1024 * 1024)?;
        connection.pragma_update(None, "cache_size", -CACHE_KIB)?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA {
            let tx = connection.transaction()?;
            for table in WORKSPACE_TABLES {
                tx.execute(&format!("DROP TABLE IF EXISTS {table}"), [])?;
            }
            tx.execute_batch(
                "CREATE TABLE files (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
                    scan_digest TEXT NOT NULL, digest TEXT, partial INTEGER NOT NULL DEFAULT 0,
                    baseline_digest TEXT, partial_since INTEGER, oversize_digest TEXT,
                    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
                 CREATE TABLE unread (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, reason TEXT NOT NULL,
                    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
                 CREATE TABLE scan_summary (
                    workspace_id TEXT NOT NULL PRIMARY KEY, too_large INTEGER NOT NULL,
                    unscanned INTEGER NOT NULL, languages TEXT NOT NULL) WITHOUT ROWID;
                 CREATE TABLE symbols (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
                    kind TEXT NOT NULL, line INTEGER NOT NULL, end_line INTEGER NOT NULL,
                    signature TEXT NOT NULL, exported INTEGER NOT NULL,
                    body_digest TEXT NOT NULL);
                 CREATE INDEX symbols_by_name ON symbols(workspace_id, name);
                 CREATE INDEX symbols_by_path ON symbols(workspace_id, path);
                 CREATE TABLE refs (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
                    line INTEGER NOT NULL);
                 CREATE INDEX refs_by_name ON refs(workspace_id, name, path);
                 CREATE INDEX refs_by_path ON refs(workspace_id, path);
                 CREATE TABLE imports (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, target TEXT NOT NULL,
                    line INTEGER NOT NULL);
                 CREATE INDEX imports_by_path ON imports(workspace_id, path);
                 CREATE TABLE baselines (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
                    kind TEXT NOT NULL, signature TEXT NOT NULL);
                 CREATE INDEX baselines_by_path ON baselines(workspace_id, path);
                 CREATE TABLE calls (
                    workspace_id TEXT NOT NULL, path TEXT NOT NULL, caller TEXT,
                    callee TEXT NOT NULL, line INTEGER NOT NULL, args INTEGER);
                 CREATE INDEX calls_by_callee ON calls(workspace_id, callee, path, line);
                 CREATE INDEX calls_by_path ON calls(workspace_id, path, line);
                 PRAGMA user_version = 5;",
            )?;
            tx.commit()?;
        }
        connection.execute("DELETE FROM scan_summary", [])?;
        // Tables added without a schema bump; older index files gain them in place.
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS extractor (revision INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS roots (
                workspace_id TEXT NOT NULL PRIMARY KEY, root TEXT NOT NULL,
                revision INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS inflight_files (
                workspace_id TEXT NOT NULL, path TEXT NOT NULL, digest TEXT NOT NULL,
                head_object TEXT, PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS inflight (
                workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
                kind TEXT NOT NULL, signature TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS inflight_by_path ON inflight(workspace_id, path);
             CREATE TABLE IF NOT EXISTS retries (
                workspace_id TEXT NOT NULL, path TEXT NOT NULL, stage TEXT NOT NULL,
                version TEXT NOT NULL, failures INTEGER NOT NULL, next_pass INTEGER NOT NULL,
                PRIMARY KEY (workspace_id, path, stage)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS passes (
                workspace_id TEXT NOT NULL PRIMARY KEY, count INTEGER NOT NULL) WITHOUT ROWID;",
        )?;
        // Columns added without a schema bump (roadmaps B10, C7, D7).
        for (table, column, kind) in [
            ("symbols", "public", "INTEGER"),
            ("symbols", "root_item", "INTEGER"),
            ("imports", "end_line", "INTEGER"),
            ("baselines", "block_digest", "TEXT"),
            ("baselines", "line", "INTEGER"),
            ("baselines", "end_line", "INTEGER"),
            ("files", "dirty", "INTEGER"),
            ("inflight", "fresh", "INTEGER"),
            ("inflight", "renamed_from", "TEXT"),
        ] {
            let has: bool = connection.query_row(
                "SELECT COUNT(*) > 0 FROM pragma_table_info(?1) WHERE name = ?2",
                [table, column],
                |r| r.get(0),
            )?;
            if !has {
                connection
                    .execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind};"))?;
            }
        }
        let tx = connection.transaction()?;
        let revision: i64 = tx.query_row(
            "SELECT COALESCE(MAX(revision), 0) FROM extractor",
            [],
            |r| r.get(0),
        )?;
        if revision < EXTRACTOR {
            let files = tx
                .prepare("SELECT workspace_id, path FROM files")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut invalidate = tx.prepare(
                "UPDATE files SET digest = NULL, baseline_digest = NULL
                 WHERE workspace_id = ?1 AND path = ?2",
            )?;
            let mut clear_baseline =
                tx.prepare("DELETE FROM baselines WHERE workspace_id = ?1 AND path = ?2")?;
            for (workspace_id, path) in files {
                if matches!(
                    Language::for_path(&path),
                    Some(Language::Rust | Language::Python | Language::TypeScript | Language::Tsx)
                ) {
                    invalidate.execute([&workspace_id, &path])?;
                    clear_baseline.execute([&workspace_id, &path])?;
                }
            }
            tx.execute("DELETE FROM retries WHERE stage = ?1", [BUILT])?;
            tx.execute("DELETE FROM extractor", [])?;
            tx.execute("INSERT INTO extractor (revision) VALUES (?1)", [EXTRACTOR])?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO retries
             SELECT workspace_id, '', ?1, '', 0, 0 FROM roots r WHERE EXISTS (
                 SELECT 1 FROM files f WHERE f.workspace_id = r.workspace_id AND digest IS NOT NULL)",
            [BUILT],
        )?;
        tx.commit()?;
        Ok(Self {
            connection,
            checkpoint_pending: false,
            log_held: false,
            files_per_pass: FILES_PER_PASS,
            settled: HashMap::new(),
            unfinished: false,
        })
    }

    pub(super) fn cache_for(&self, files: usize) -> Result<(), Failure> {
        let kib = if files < MANY_FILES {
            CACHE_KIB
        } else {
            4 * CACHE_KIB
        };
        self.connection.pragma_update(None, "cache_size", -kib)?;
        Ok(())
    }

    /// Parse at most `files` per pass from now on. Only tests set it.
    pub(crate) fn set_files_per_pass(&mut self, files: usize) {
        self.files_per_pass = files;
    }

    /// A reader for the request path. It never creates or changes the file.
    pub fn open_reader(path: &Path) -> Result<Self, Failure> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(std::time::Duration::from_millis(100))?;
        Ok(Self {
            connection,
            checkpoint_pending: false,
            log_held: false,
            files_per_pass: FILES_PER_PASS,
            settled: HashMap::new(),
            unfinished: false,
        })
    }

    /// The exported symbols of the last version of `path` that parsed
    /// cleanly, and that version's digest. Interface comparisons start from
    /// here, so a partial parse in between cannot hide a removal.
    pub(super) fn baseline(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<Option<(String, FileGraph)>, Failure> {
        let digest: Option<String> = self
            .query_opt(
                "SELECT baseline_digest FROM files WHERE workspace_id = ?1 AND path = ?2",
                params![workspace_id, path],
                |r| r.get(0),
            )?
            .flatten();
        let Some(digest) = digest else {
            return Ok(None);
        };
        let symbols = self.query_all(
            "SELECT name, kind, signature, block_digest, line, end_line FROM baselines
             WHERE workspace_id = ?1 AND path = ?2",
            params![workspace_id, path],
            |r| {
                Ok(Symbol {
                    name: r.get(0)?,
                    kind: SymbolKind::parse(&r.get::<_, String>(1)?)
                        .unwrap_or(SymbolKind::Function),
                    line: r.get::<_, Option<u32>>(4)?.unwrap_or(0),
                    end_line: r.get::<_, Option<u32>>(5)?.unwrap_or(0),
                    signature: r.get(2)?,
                    exported: true,
                    public: false,
                    bytes: 0..0,
                    block: None,
                    block_digest: r.get(3)?,
                })
            },
        )?;
        Ok(Some((
            digest,
            FileGraph {
                symbols,
                ..FileGraph::default()
            },
        )))
    }

    pub(super) fn notice(
        &self,
        workspace_id: &str,
        path: &str,
        (before_digest, before): (String, FileGraph),
        (digest, after): (String, &FileGraph),
    ) -> Result<Option<Notice>, Failure> {
        let counts = |sig: &Option<String>| {
            crate::text::signature::arity(Language::for_path(path)?, sig.as_deref()?)
        };
        let changes = langspan_graph::diff(&before, after)
            .into_iter()
            .map(|change| {
                let (mut after_name, mut evidence) = (None, None);
                let (label, prev, next, number) = match change.change {
                    Change::Removed => (
                        "removed",
                        written(&before, &change.name, change.kind),
                        None,
                        None,
                    ),
                    Change::SignatureChanged { before, after } => {
                        ("signature_changed", Some(before), Some(after), None)
                    }
                    Change::Renamed {
                        to,
                        before,
                        after,
                        evidence: why,
                    } => {
                        after_name = Some(to);
                        evidence = Some(why.name().to_owned());
                        ("renamed", Some(before), Some(after), None)
                    }
                    Change::DefinitionsAdded {
                        signatures,
                        before,
                        after,
                    } => (
                        "definition_added",
                        None,
                        Some(signatures),
                        Some((before, after)),
                    ),
                    Change::DefinitionsRemoved {
                        signatures,
                        before,
                        after,
                    } => (
                        "definition_removed",
                        Some(signatures),
                        None,
                        Some((before, after)),
                    ),
                    Change::Added => (
                        "added",
                        None,
                        written(after, &change.name, change.kind),
                        None,
                    ),
                };
                let arity = |sig| {
                    (label != "added" && number.is_none())
                        .then(|| counts(sig))
                        .flatten()
                };
                InterfaceChange {
                    before_name: after_name.is_some().then(|| change.name.clone()),
                    name: change.name,
                    kind: change.kind.name().into(),
                    change: label.into(),
                    before_arity: arity(&prev),
                    after_arity: arity(&next),
                    before_count: number.map(|(b, _)| b),
                    after_count: number.map(|(_, a)| a),
                    before: prev,
                    after: next,
                    after_name,
                    evidence,
                    before_path: None,
                    private: false,
                }
            })
            .take(langspan_core::NOTICE_CHANGES)
            .collect::<Vec<_>>();
        let own = self.unreleased(workspace_id, path)?;
        let changes: Vec<InterfaceChange> = changes
            .into_iter()
            .filter(|c| {
                !matches!(c.change.as_str(), "removed" | "renamed")
                    || !own.contains(&(c.name.clone(), c.kind.clone()))
            })
            .collect();
        if changes.is_empty() {
            return Ok(None);
        }
        let names: Vec<&str> = changes
            .iter()
            .flat_map(|c| [Some(c.name.as_str()), c.after_name.as_deref()])
            .flatten()
            .collect();
        Ok(Some(Notice {
            path: path.into(),
            pass: 0,
            before_digest,
            digest,
            dependents: self.dependents(workspace_id, Some(path), &names)?,
            changes,
        }))
    }

    /// Names of `path` that `HEAD` has no export of, from the last in-flight comparison.
    fn unreleased(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<BTreeSet<(String, String)>, Failure> {
        let not_in_head = self.query_opt(
            "SELECT head_object IS NULL FROM inflight_files WHERE workspace_id = ?1 AND path = ?2",
            params![workspace_id, path],
            |r| r.get::<_, bool>(0),
        )?;
        self.query_all(
            "SELECT name, kind FROM inflight WHERE workspace_id = ?1 AND path = ?2
             AND (fresh = 1 OR ?3)",
            params![workspace_id, path, not_in_head == Some(true)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Files moved whole in this scan (roadmap D7), old path to new: a removed
    /// path whose indexed content parsed cleanly paired uniquely with a new
    /// path of the exact same content and language.
    pub(super) fn moves(
        &self,
        workspace_id: &str,
        indexed: &BTreeMap<String, (Option<String>, Option<String>)>,
        removed: &[String],
        files: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, Failure> {
        let mut gone: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for path in removed {
            let Some((Some(digest), _)) = indexed.get(path) else {
                continue;
            };
            let clean: Option<Option<String>> = self.query_opt(
                "SELECT baseline_digest FROM files WHERE workspace_id = ?1 AND path = ?2",
                params![workspace_id, path],
                |r| r.get(0),
            )?;
            if clean.flatten().as_ref() == Some(digest) {
                gone.entry(digest).or_default().push(path);
            }
        }
        let mut came: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (path, digest) in files.iter().filter(|(p, _)| !indexed.contains_key(*p)) {
            came.entry(digest).or_default().push(path);
        }
        let mut moved = BTreeMap::new();
        for (digest, from) in gone {
            if let ([from], Some([to])) = (from.as_slice(), came.get(digest).map(Vec::as_slice))
                && Language::for_path(from).is_some()
                && Language::for_path(from) == Language::for_path(to)
            {
                moved.insert((*from).to_owned(), (*to).to_owned());
            }
        }
        Ok(moved)
    }

    /// The notice for a file moved whole from `from` to `to`: exported
    /// definitions, or private definitions when none are exported, or the file
    /// itself when it defines nothing.
    pub(super) fn moved_notice(
        &self,
        workspace_id: &str,
        from: &str,
        to: &str,
        (digest, before): (String, FileGraph),
    ) -> Result<Option<Notice>, Failure> {
        let exports = !before.symbols.is_empty();
        let mut seen = BTreeSet::new();
        let mut definitions: Vec<(String, String, String)> = if exports {
            before
                .symbols
                .iter()
                .filter(|s| seen.insert((s.name.clone(), s.kind.name().to_owned())))
                .filter_map(|s| {
                    let sig = written(&before, &s.name, s.kind)?;
                    Some((s.name.clone(), s.kind.name().into(), sig))
                })
                .collect()
        } else {
            self.symbols_in(workspace_id, from, u32::MAX)?
                .into_iter()
                .filter(|s| {
                    !s.exported
                        && s.signature.len() <= 256
                        && !s.signature.chars().any(char::is_control)
                        && seen.insert((s.name.clone(), s.kind.clone()))
                })
                .map(|s| (s.name, s.kind, s.signature))
                .collect()
        };
        if definitions.is_empty() {
            let name = moved_file_name(from);
            definitions.push((name.clone(), "file".into(), name));
        }
        let changes: Vec<InterfaceChange> = definitions
            .into_iter()
            .take(langspan_core::NOTICE_CHANGES)
            .map(|(name, kind, sig)| InterfaceChange {
                name: name.clone(),
                kind,
                change: "renamed".into(),
                before: Some(sig.clone()),
                after: Some(sig),
                after_name: Some(name.clone()),
                before_name: Some(name),
                evidence: Some(langspan_core::FILE_MOVED.into()),
                before_path: Some(from.into()),
                private: !exports,
                before_arity: None,
                after_arity: None,
                before_count: None,
                after_count: None,
            })
            .collect();
        let names: Vec<&str> = changes.iter().map(|c| c.name.as_str()).collect();
        Ok(Some(Notice {
            path: to.into(),
            pass: 0,
            dependents: if exports {
                self.dependents(workspace_id, Some(from), &names)?
            } else {
                Vec::new()
            },
            digest: format!("moved from {from}"),
            before_digest: digest,
            changes,
        }))
    }

    /// Forget what was indexed for `workspace_id` when its root or registration
    /// revision changed (or when upgraded from an index with no `roots` row).
    pub(super) fn start_again_at(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
    ) -> Result<(), Failure> {
        if self.indexed_as(workspace_id, root, revision)? {
            return Ok(());
        }
        let tx = self.connection.transaction()?;
        for table in WORKSPACE_TABLES {
            tx.execute(
                &format!("DELETE FROM {table} WHERE workspace_id = ?1"),
                [workspace_id],
            )?;
        }
        tx.execute(
            "INSERT INTO roots(workspace_id, root, revision) VALUES (?1, ?2, ?3)
             ON CONFLICT(workspace_id) DO UPDATE SET root = excluded.root,
                revision = excluded.revision",
            params![workspace_id, root.to_string_lossy(), revision],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Whether what the index holds for `workspace_id` was indexed at `root`
    /// and `revision`.
    pub(super) fn indexed_as(
        &self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
    ) -> Result<bool, Failure> {
        let indexed: Option<(String, u32)> = self.query_opt(
            "SELECT root, revision FROM roots WHERE workspace_id = ?1",
            [workspace_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(indexed
            .is_some_and(|(at, rev)| at == root.to_string_lossy().as_ref() && rev == revision))
    }

    /// Count one more indexing pass of the workspace and return its number.
    pub(super) fn next_pass(&self, workspace_id: &str) -> Result<i64, Failure> {
        self.query_one(
            "INSERT INTO passes(workspace_id, count) VALUES (?1, 1)
             ON CONFLICT(workspace_id) DO UPDATE SET count = count + 1 RETURNING count",
            [workspace_id],
            |r| r.get(0),
        )
    }

    /// Write what the index holds for `of` to `out` in `crate::graph::index_file`
    /// format. Stops with an error past `index_file::MAX_FILE_BYTES` or at
    /// `deadline`.
    pub(crate) fn export(
        &self,
        of: &crate::ids::registration::Registration,
        out: &mut impl std::io::Write,
        now_ms: u64,
        deadline: Instant,
    ) -> Result<Exported, Failure> {
        use super::index_file::{CallRow, FileRecord, Header, ImportRow, NameLine, SymbolRow};
        let ws = of.workspace_id.as_str();
        let snapshot = self.connection.unchecked_transaction()?;
        if !self.indexed_as(ws, &of.root, of.revision)? {
            return Err(format!(
                "the index holds nothing for workspace {ws} yet; wait for its first scan and try again"
            )
            .into());
        }
        let mut exported = Exported {
            files: 0,
            partial_files: 0,
            bytes: 0,
        };
        write_line(
            out,
            &mut exported.bytes,
            &Header {
                format: super::index_file::FORMAT.into(),
                schema: SCHEMA,
                workspace_root: of
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                created_at: now_ms,
            },
        )?;
        let files: Vec<(String, String, bool)> = self.query_all(
            "SELECT path, digest, partial FROM files
             WHERE workspace_id = ?1 AND digest IS NOT NULL ORDER BY path",
            [ws],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        for (path, digest, partial) in files {
            if Instant::now() >= deadline {
                return Err("the export did not finish in time; nothing usable was written".into());
            }
            let key = params![ws, path];
            let symbols = self.query_all(
                "SELECT name, kind, line, end_line, signature, exported, body_digest
                 FROM symbols WHERE workspace_id = ?1 AND path = ?2 ORDER BY rowid",
                key,
                |r| {
                    Ok(SymbolRow {
                        name: r.get(0)?,
                        kind: r.get(1)?,
                        line: r.get(2)?,
                        end_line: r.get(3)?,
                        signature: r.get(4)?,
                        exported: r.get(5)?,
                        body_digest: r.get(6)?,
                    })
                },
            )?;
            let refs = self.query_all(
                "SELECT name, line FROM refs WHERE workspace_id = ?1 AND path = ?2 ORDER BY rowid",
                key,
                |r| {
                    Ok(NameLine {
                        name: r.get(0)?,
                        line: r.get(1)?,
                    })
                },
            )?;
            let imports = self.query_all(
                "SELECT target, line FROM imports WHERE workspace_id = ?1 AND path = ?2 ORDER BY rowid",
                key,
                |r| Ok(ImportRow { target: r.get(0)?, line: r.get(1)? }),
            )?;
            let calls = self.query_all(
                "SELECT caller, callee, line, args FROM calls WHERE workspace_id = ?1 AND path = ?2 ORDER BY rowid",
                key,
                |r| {
                    Ok(CallRow {
                        caller: r.get(0)?,
                        callee: r.get(1)?,
                        line: r.get(2)?,
                        args: r.get(3)?,
                    })
                },
            )?;
            write_line(
                out,
                &mut exported.bytes,
                &FileRecord {
                    path,
                    digest,
                    partial,
                    symbols,
                    refs,
                    imports,
                    calls,
                },
            )?;
            exported.files += 1;
            exported.partial_files += u32::from(partial);
        }
        snapshot.commit()?;
        Ok(exported)
    }

    /// Read an export from `input` into the index for `of`. Loads only files
    /// whose digest matches disk now, that `scan` lists, and that the index
    /// does not already hold. All or nothing on error or `deadline`.
    pub(crate) fn import(
        &mut self,
        of: &crate::ids::registration::Registration,
        scan: &ScanView,
        input: &mut impl std::io::BufRead,
        apply: bool,
        now_ms: u64,
        deadline: Instant,
    ) -> Result<Imported, Failure> {
        use super::index_file::{MAX_LINE_BYTES, Seen, Skip, parse_header, parse_record};
        use crate::text::{BoundedLine, read_bounded_line};
        let ws = of.workspace_id.as_str();
        let mut line = Vec::new();
        match read_bounded_line(input, &mut line, MAX_LINE_BYTES)? {
            BoundedLine::Read => parse_header(&line, SCHEMA)?,
            BoundedLine::TooLong => {
                return Err("the first line is not an index export header: it is too long".into());
            }
            BoundedLine::End => {
                return Err("the file is empty: it has no index export header".into());
            }
        };
        if apply {
            self.settled.remove(ws);
            self.retry_checkpoint()?;
            self.start_again_at(ws, &of.root, of.revision)?;
        }
        let held: BTreeSet<String> = if self.indexed_as(ws, &of.root, of.revision)? {
            self.query_all(
                "SELECT path FROM files WHERE workspace_id = ?1 AND digest IS NOT NULL",
                [ws],
                |r| r.get(0),
            )?
        } else {
            BTreeSet::new()
        };
        let tx = self.connection.transaction()?;
        let mut counts = Imported::default();
        let mut seen = Seen::default();
        loop {
            if Instant::now() >= deadline {
                return Err("the import did not finish in time; the index is unchanged".into());
            }
            let record = match read_bounded_line(input, &mut line, MAX_LINE_BYTES)? {
                BoundedLine::End => break,
                BoundedLine::TooLong => {
                    counts.over_limits += 1;
                    continue;
                }
                BoundedLine::Read if line.iter().all(u8::is_ascii_whitespace) => continue,
                BoundedLine::Read => match parse_record(&line) {
                    Ok(record) => record,
                    Err(Skip::OverLimits(_)) => {
                        counts.over_limits += 1;
                        continue;
                    }
                    Err(Skip::Malformed(_)) => {
                        counts.malformed += 1;
                        continue;
                    }
                },
            };
            if !seen.first(&record.path) {
                counts.malformed += 1;
                continue;
            }
            if held.contains(&record.path) {
                counts.kept += 1;
                continue;
            }
            let Some(scanned) = scan.files.get(&record.path).filter(|_| {
                read_exact_version(&of.root, &record.path, &record.digest, MAX_SOURCE_BYTES)
                    .is_some()
            }) else {
                counts.different += 1;
                continue;
            };
            counts.loaded += 1;
            if apply {
                load(&tx, ws, scanned, &record, now_ms)?;
            }
        }
        if apply {
            mark_built(&tx, ws)?;
            tx.commit()?;
            self.checkpoint_after_batch();
        }
        Ok(counts)
    }
}

pub(super) fn mark_built(tx: &Connection, workspace_id: &str) -> Result<(), Failure> {
    tx.prepare_cached("INSERT OR IGNORE INTO retries VALUES (?1, '', ?2, '', 0, 0)")?
        .execute([workspace_id, BUILT])?;
    Ok(())
}

/// For each call, in the same order, the name of the innermost definition
/// whose lines hold its line.
pub(super) fn innermost<'a>(
    symbols: &'a [Symbol],
    calls: &[langspan_graph::Call],
) -> Vec<Option<&'a str>> {
    let mut definitions: Vec<&Symbol> = symbols.iter().collect();
    definitions.sort_by_key(|s| (s.line, std::cmp::Reverse(s.end_line)));
    let mut definitions = definitions.into_iter().peekable();
    let mut order: Vec<(usize, u32)> = calls.iter().enumerate().map(|(i, c)| (i, c.line)).collect();
    order.sort_by_key(|&(_, line)| line);
    let mut open: Vec<&Symbol> = Vec::new();
    let mut found = vec![None; calls.len()];
    for (index, line) in order {
        while let Some(symbol) = definitions.next_if(|s| s.line <= line) {
            while open.last().is_some_and(|top| top.end_line < symbol.line) {
                open.pop();
            }
            open.push(symbol);
        }
        while open.last().is_some_and(|top| top.end_line < line) {
            open.pop();
        }
        if let Some(slot) = found.get_mut(index) {
            *slot = open.last().map(|s| s.name.as_str());
        }
    }
    found
}

/// Write `value` as one JSON line, counting `bytes`, and refuse past the
/// most an import reads.
fn write_line(
    out: &mut impl std::io::Write,
    bytes: &mut u64,
    value: &impl serde::Serialize,
) -> Result<(), Failure> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    *bytes += line.len() as u64;
    if *bytes > super::index_file::MAX_FILE_BYTES {
        return Err(format!(
            "the export would be larger than {} MiB, the most an import reads",
            super::index_file::MAX_FILE_BYTES / (1024 * 1024)
        )
        .into());
    }
    out.write_all(&line)?;
    Ok(())
}

/// Replace what the index holds of `path` with `file`, its version `digest`.
pub(super) fn write_file(
    tx: &Connection,
    workspace_id: &str,
    path: &str,
    digest: &str,
    file: &super::parse::ParsedFile,
    now_ms: u64,
) -> Result<(), Failure> {
    let graph = &file.graph;
    for table in ["symbols", "refs", "imports", "calls"] {
        tx.prepare_cached(&format!(
            "DELETE FROM {table} WHERE workspace_id = ?1 AND path = ?2"
        ))?
        .execute(params![workspace_id, path])?;
    }
    let mut insert = tx.prepare_cached(
        "INSERT INTO symbols(workspace_id,path,name,kind,line,end_line,signature,exported,body_digest,public,root_item)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    for (symbol, body) in graph.symbols.iter().zip(&file.bodies) {
        insert.execute(params![
            workspace_id,
            path,
            symbol.name,
            symbol.kind.name(),
            symbol.line,
            symbol.end_line,
            symbol.signature,
            symbol.exported,
            body,
            symbol.public,
            file.language != Language::Rust || graph.rust_root_items.contains(&symbol.bytes.start)
        ])?;
    }
    let mut insert = tx.prepare_cached("INSERT INTO calls VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for (call, caller) in file.calls.iter().zip(&file.callers) {
        insert.execute(params![
            workspace_id,
            path,
            caller,
            call.name,
            call.line,
            call.args
        ])?;
    }
    let mut insert = tx.prepare_cached("INSERT INTO refs VALUES (?1, ?2, ?3, ?4)")?;
    for reference in &graph.references {
        insert.execute(params![workspace_id, path, reference.name, reference.line])?;
    }
    let mut insert = tx.prepare_cached("INSERT INTO imports VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for import in &graph.imports {
        insert.execute(params![
            workspace_id,
            path,
            import.name,
            import.line,
            import.end_line
        ])?;
    }
    tx.prepare_cached(
        "UPDATE files SET digest = ?3, partial = ?4, oversize_digest = NULL,
            partial_since = CASE WHEN NOT ?4 THEN NULL
                WHEN partial = 1 AND partial_since IS NOT NULL THEN partial_since
                ELSE ?5 END
         WHERE workspace_id = ?1 AND path = ?2",
    )?
    .execute(params![
        workspace_id,
        path,
        digest,
        graph.partial,
        now_ms as i64
    ])?;
    if graph.partial {
        return Ok(());
    }
    tx.prepare_cached("DELETE FROM baselines WHERE workspace_id = ?1 AND path = ?2")?
        .execute(params![workspace_id, path])?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO baselines(workspace_id, path, name, kind, signature,
            block_digest, line, end_line)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for symbol in graph.symbols.iter().filter(|symbol| symbol.exported) {
        insert.execute(params![
            workspace_id,
            path,
            symbol.name,
            symbol.kind.name(),
            symbol.signature,
            symbol.block_digest,
            symbol.line,
            symbol.end_line
        ])?;
    }
    tx.prepare_cached(
        "UPDATE files SET baseline_digest = ?3 WHERE workspace_id = ?1 AND path = ?2",
    )?
    .execute(params![workspace_id, path, digest])?;
    Ok(())
}

/// Write one checked file record as a first indexing of `path` would.
fn load(
    tx: &Transaction<'_>,
    ws: &str,
    scanned: &str,
    record: &super::index_file::FileRecord,
    now_ms: u64,
) -> Result<(), Failure> {
    let path = record.path.as_str();
    delete_for_path(
        tx,
        &["symbols", "refs", "imports", "calls", "baselines"],
        ws,
        path,
    )?;
    tx.execute(
        "DELETE FROM retries WHERE workspace_id = ?1 AND path = ?2 AND stage = ?3",
        params![ws, path, Retries::INDEX],
    )?;
    tx.execute(
        "INSERT INTO files(workspace_id, path, scan_digest, digest, partial, baseline_digest,
            partial_since, oversize_digest)
         VALUES (?1, ?2, ?3, ?4, ?5, CASE WHEN ?5 THEN NULL ELSE ?4 END,
            CASE WHEN ?5 THEN ?6 ELSE NULL END, NULL)
         ON CONFLICT(workspace_id, path) DO UPDATE SET scan_digest = excluded.scan_digest,
            digest = excluded.digest, partial = excluded.partial,
            baseline_digest = excluded.baseline_digest, partial_since = excluded.partial_since,
            oversize_digest = NULL",
        params![
            ws,
            path,
            scanned,
            record.digest,
            record.partial,
            now_ms as i64
        ],
    )?;
    let mut ins_sym =
        tx.prepare_cached("INSERT INTO symbols(workspace_id,path,name,kind,line,end_line,signature,exported,body_digest) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
    let mut ins_base = tx.prepare_cached(
        "INSERT INTO baselines(workspace_id, path, name, kind, signature) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for s in &record.symbols {
        ins_sym.execute(params![
            ws,
            path,
            s.name,
            s.kind,
            s.line,
            s.end_line,
            s.signature,
            s.exported,
            s.body_digest
        ])?;
        // Exports carry no block digest; imported baselines match pre-B10 rows.
        if !record.partial && s.exported {
            ins_base.execute(params![ws, path, s.name, s.kind, s.signature])?;
        }
    }
    let mut ins_call = tx.prepare_cached("INSERT INTO calls VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for c in &record.calls {
        ins_call.execute(params![ws, path, c.caller, c.callee, c.line, c.args])?;
    }
    let mut ins_ref = tx.prepare_cached("INSERT INTO refs VALUES (?1, ?2, ?3, ?4)")?;
    for r in &record.refs {
        ins_ref.execute(params![ws, path, r.name, r.line])?;
    }
    let mut ins_imp = tx.prepare_cached(
        "INSERT INTO imports(workspace_id,path,target,line) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for i in &record.imports {
        ins_imp.execute(params![ws, path, i.target, i.line])?;
    }
    Ok(())
}

/// The file's bytes, only if they are still exactly the scanned version and
/// at most `max` long.
pub(super) fn read_exact_version(
    root: &Path,
    path: &str,
    digest: &str,
    max: usize,
) -> Option<Vec<u8>> {
    let full = root.join(path);
    if !fs::symlink_metadata(&full).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&full)
        .ok()?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max && crate::ids::sha256::hex(&crate::ids::sha256::digest(&bytes)) == digest)
        .then_some(bytes)
}

/// The indexable part of a complete scan: regular files in a supported
/// language, with the digest the scan recorded.
pub fn indexable(snapshot: &crate::git::observer::Snapshot) -> BTreeMap<String, String> {
    snapshot
        .files
        .iter()
        .filter(|(path, v)| {
            v.kind == crate::git::observer::FileKind::Regular && Language::for_path(path).is_some()
        })
        .filter_map(|(path, v)| Some((path.clone(), v.digest.clone()?)))
        .collect()
}

/// Unread files kept by path, per workspace. Past this the scan's counts
/// still hold, but those paths are not named.
pub const MAX_UNREAD: usize = 4096;

/// Extensions of source languages the index has no grammar for. Other
/// files (documentation, data, images) are not counted.
pub(super) const OTHER_SOURCE: &[&str] = &[
    "clj", "cljs", "dart", "elm", "erl", "ex", "exs", "fs", "fsx", "groovy", "hrl", "hs", "jl",
    "lua", "m", "ml", "mli", "mm", "nim", "pl", "pm", "r", "scala", "svelte", "vue", "zig",
];

/// What the last complete scan listed but the index cannot read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanBlind {
    /// Supported-language files the scan did not read, the first `MAX_UNREAD`
    /// in path order.
    pub unread: BTreeMap<String, crate::git::observer::Unread>,
    /// All of them, by reason.
    pub too_large: u32,
    pub unscanned: u32,
    /// Other source files the scan listed, by extension.
    pub languages: BTreeMap<String, u32>,
}

/// One complete scan as the indexer needs it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanView {
    pub files: BTreeMap<String, String>,
    pub unobserved: BTreeSet<String>,
    pub blind: ScanBlind,
    /// Indexable files differing from `HEAD`, each with its `HEAD` blob if any.
    pub dirty: BTreeMap<String, Option<String>>,
    /// Whether `dirty` came from Git; synthetic scans leave it false.
    pub vs_head: bool,
    /// Paths gone from the worktree but still in `HEAD` or the Git index.
    pub missing: BTreeSet<String>,
}

impl ScanView {
    pub fn of(snapshot: &crate::git::observer::Snapshot) -> Self {
        use crate::git::observer::{FileKind, Unread};
        let mut blind = ScanBlind::default();
        for (path, reason) in &snapshot.unread {
            if Language::for_path(path).is_none() {
                continue;
            }
            match reason {
                Unread::TooLarge => blind.too_large += 1,
                Unread::Omitted => blind.unscanned += 1,
            }
            if blind.unread.len() < MAX_UNREAD {
                blind.unread.insert(path.clone(), *reason);
            }
        }
        let listed = snapshot
            .files
            .iter()
            .filter(|(_, v)| v.kind == FileKind::Regular)
            .map(|(p, _)| p)
            .chain(snapshot.unread.keys());
        for path in listed {
            let name = path.rsplit('/').next().unwrap_or(path);
            let Some((_, ext)) = name.rsplit_once('.') else {
                continue;
            };
            let ext = ext.to_ascii_lowercase();
            if OTHER_SOURCE.contains(&ext.as_str()) {
                *blind.languages.entry(format!(".{ext}")).or_default() += 1;
            }
        }
        let files = indexable(snapshot);
        let dirty = snapshot
            .files
            .iter()
            .filter(|(p, v)| v.dirty && files.contains_key(*p))
            .map(|(p, _)| (p.clone(), snapshot.head_objects.get(p).cloned()))
            .collect();
        let missing = snapshot
            .files
            .iter()
            .filter(|(_, v)| v.kind == FileKind::Missing)
            .map(|(p, _)| p.clone())
            .collect();
        Self {
            files,
            unobserved: snapshot.unobserved.clone(),
            blind,
            dirty,
            vs_head: true,
            missing,
        }
    }
}

/// Replace the workspace's record of its last scan's blind spots, rewriting
/// unread rows only when they changed.
pub(super) fn write_scan_blind(
    tx: &Transaction<'_>,
    workspace_id: &str,
    blind: &ScanBlind,
) -> Result<(), Failure> {
    use crate::git::observer::Unread;
    let reason = |r: &Unread| match r {
        Unread::TooLarge => "too_large",
        Unread::Omitted => "unscanned",
    };
    let stored: BTreeMap<String, String> = tx
        .prepare_cached("SELECT path, reason FROM unread WHERE workspace_id = ?1")?
        .query_map([workspace_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let same = stored.len() == blind.unread.len()
        && stored
            .iter()
            .zip(&blind.unread)
            .all(|((a, ra), (b, rb))| a == b && ra == reason(rb));
    if !same {
        tx.execute("DELETE FROM unread WHERE workspace_id = ?1", [workspace_id])?;
        let mut insert = tx.prepare_cached("INSERT INTO unread VALUES (?1, ?2, ?3)")?;
        for (path, why) in &blind.unread {
            insert.execute(params![workspace_id, path, reason(why)])?;
        }
    }
    tx.execute(
        "INSERT INTO scan_summary VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(workspace_id) DO UPDATE SET too_large = excluded.too_large,
            unscanned = excluded.unscanned, languages = excluded.languages",
        params![
            workspace_id,
            blind.too_large,
            blind.unscanned,
            serde_json::to_string(&blind.languages)?
        ],
    )?;
    Ok(())
}
