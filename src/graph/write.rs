//! The write side of the index: opening it, interface notices and the scan
//! the indexer reads.

use super::compact::delete_workspaces;
use super::*;
use crate::git::observer::{BLOB, FileKind, Unread, Version};
use langspan_core::InterfaceChange;
use langspan_graph::{Change, FileGraph, Language, Symbol, SymbolKind};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Params, Row, Transaction, params};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Read,
    path::Path,
};

const PAGE_BYTES: i64 = 8192;
const CACHE_KIB: i64 = 32 * 1024;
const MANY_FILES: usize = 100;

/// Every per-workspace table except `roots`.
pub(super) const WORKSPACE_TABLES: &[&str] = &[
    "files",
    "totals",
    "unread",
    "scan_summary",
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

const CARRIED: [(&str, &str); 3] = [
    (
        "files",
        "path, scan_digest, digest, partial, oversize_digest, dirty, content, baseline",
    ),
    ("inflight_files", "path, digest, head_object"),
    (
        "inflight",
        "path, name, kind, signature, fresh, renamed_from",
    ),
];

/// A workspace ID has no blank, so nobody can ask for this one.
pub(super) fn aside(workspace_id: &str) -> String {
    format!("{workspace_id} gone")
}

fn carry(tx: &Transaction<'_>, from: &str, to: &str, paths: &str) -> Result<(), Failure> {
    let those = "workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2))";
    for (table, row) in CARRIED {
        tx.execute(
            &format!(
                "INSERT INTO {table}(workspace_id, {row}) SELECT ?3, {row} FROM {table} WHERE {those}"
            ),
            params![from, paths, to],
        )?;
        tx.execute(
            &format!("DELETE FROM {table} WHERE {those}"),
            params![from, paths],
        )?;
    }
    Ok(())
}

/// No scan digest: it had a twin, and after a restart nobody knows what came since.
pub(super) fn put_aside(
    tx: &Transaction<'_>,
    workspace_id: &str,
    removed: &[String],
) -> Result<(), Failure> {
    if removed.is_empty() {
        return Ok(());
    }
    let paths = serde_json::to_string(removed)?;
    carry(tx, workspace_id, &aside(workspace_id), &paths)?;
    tx.execute(
        "UPDATE files AS gone SET scan_digest = ''
         WHERE workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2)) AND EXISTS
             (SELECT 1 FROM files WHERE content = gone.content AND workspace_id = ?3)",
        params![aside(workspace_id), paths, workspace_id],
    )?;
    tx.execute(
        "DELETE FROM retries WHERE workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2))",
        params![workspace_id, paths],
    )?;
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

const TABLES: &str = "
CREATE TABLE files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    scan_digest TEXT NOT NULL, digest TEXT, partial INTEGER NOT NULL DEFAULT 0,
    oversize_digest TEXT, dirty INTEGER,
    content INTEGER, baseline INTEGER,
    behind INTEGER AS (digest IS NOT scan_digest), blind INTEGER AS (partial OR digest IS NOT scan_digest),
    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
CREATE TABLE totals (
    workspace_id TEXT NOT NULL PRIMARY KEY, files INTEGER NOT NULL DEFAULT 0,
    behind INTEGER NOT NULL DEFAULT 0, partial INTEGER NOT NULL DEFAULT 0,
    blind INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TRIGGER file_added AFTER INSERT ON files BEGIN
    INSERT INTO totals(workspace_id) VALUES (new.workspace_id) ON CONFLICT DO NOTHING;
    UPDATE totals SET files = files + 1, behind = behind + new.behind,
        partial = partial + new.partial, blind = blind + new.blind
    WHERE workspace_id = new.workspace_id;
END;
CREATE TRIGGER file_changed AFTER UPDATE OF digest, scan_digest, partial ON files BEGIN
    UPDATE totals SET behind = behind + new.behind - old.behind,
        partial = partial + new.partial - old.partial, blind = blind + new.blind - old.blind
    WHERE workspace_id = new.workspace_id;
END;
CREATE TRIGGER file_removed AFTER DELETE ON files BEGIN
    UPDATE totals SET files = files - 1, behind = behind - old.behind,
        partial = partial - old.partial, blind = blind - old.blind
    WHERE workspace_id = old.workspace_id;
END;
CREATE INDEX files_by_content ON files(content, workspace_id);
CREATE INDEX files_changed ON files(workspace_id, path) WHERE dirty;
CREATE INDEX files_by_baseline ON files(baseline) WHERE baseline IS NOT content;
CREATE TABLE contents (
    id INTEGER PRIMARY KEY, project INTEGER NOT NULL, key TEXT NOT NULL,
    partial INTEGER NOT NULL, sha256 TEXT NOT NULL, UNIQUE (project, key));
CREATE TABLE mentions (
    name TEXT NOT NULL, project INTEGER NOT NULL, content INTEGER NOT NULL,
    lines TEXT NOT NULL, PRIMARY KEY (name, project, content)) WITHOUT ROWID;
CREATE INDEX mentions_by_content ON mentions(content);
CREATE TABLE symbols (
    name TEXT NOT NULL, project INTEGER NOT NULL, content INTEGER NOT NULL,
    place INTEGER NOT NULL,
    kind TEXT NOT NULL, line INTEGER NOT NULL, end_line INTEGER NOT NULL,
    signature TEXT NOT NULL, exported INTEGER NOT NULL, body_digest TEXT NOT NULL,
    block_digest TEXT, PRIMARY KEY (name, project, content, place)) WITHOUT ROWID;
CREATE INDEX symbols_by_content ON symbols(content);
CREATE TRIGGER content_left AFTER DELETE ON files BEGIN
    DELETE FROM contents WHERE id IN (old.content, old.baseline)
    AND NOT EXISTS (SELECT 1 FROM files WHERE content = id)
    AND NOT EXISTS (SELECT 1 FROM files WHERE baseline = id AND baseline IS NOT content);
END;
CREATE TRIGGER content_replaced AFTER UPDATE OF content ON files BEGIN
    DELETE FROM contents WHERE id IN (old.content, old.baseline)
    AND NOT EXISTS (SELECT 1 FROM files WHERE content = id)
    AND NOT EXISTS (SELECT 1 FROM files WHERE baseline = id AND baseline IS NOT content);
END;
CREATE TRIGGER content_gone AFTER DELETE ON contents BEGIN
    DELETE FROM mentions WHERE content = old.id;
    DELETE FROM symbols WHERE content = old.id;
END;
CREATE VIEW defined AS
    SELECT r.workspace_id, f.path, s.*
    FROM roots r CROSS JOIN symbols s USING (project)
    CROSS JOIN files f INDEXED BY files_by_content
    ON f.content = s.content AND f.workspace_id = r.workspace_id;
CREATE VIEW mentioned AS
    SELECT r.workspace_id, f.path, m.content, m.name, m.lines
    FROM roots r CROSS JOIN mentions m USING (project)
    CROSS JOIN files f INDEXED BY files_by_content
    ON f.content = m.content AND f.workspace_id = r.workspace_id;
CREATE TABLE unread (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
CREATE TABLE scan_summary (
    workspace_id TEXT NOT NULL PRIMARY KEY, unread INTEGER NOT NULL,
    changed INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE roots (
    workspace_id TEXT NOT NULL PRIMARY KEY, root TEXT NOT NULL,
    revision INTEGER NOT NULL, project INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE projects (id INTEGER PRIMARY KEY, common_dir TEXT NOT NULL UNIQUE);
CREATE TABLE inflight_files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, digest TEXT NOT NULL,
    head_object TEXT, PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;
CREATE TABLE inflight (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL, signature TEXT NOT NULL, fresh INTEGER, renamed_from TEXT);
CREATE INDEX inflight_by_path ON inflight(workspace_id, path);
CREATE TABLE retries (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, stage TEXT NOT NULL,
    version TEXT NOT NULL, failures INTEGER NOT NULL, next_pass INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, path, stage)) WITHOUT ROWID;
CREATE TABLE passes (
    workspace_id TEXT NOT NULL PRIMARY KEY, count INTEGER NOT NULL) WITHOUT ROWID;";

fn writer(path: &Path) -> Result<Connection, Failure> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_millis(250))?;
    connection.pragma_update(None, "page_size", PAGE_BYTES)?;
    let _: String = connection.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "journal_size_limit", 64 * 1024 * 1024)?;
    connection.pragma_update(None, "cache_size", -CACHE_KIB)?;
    Ok(connection)
}

fn content_key(path: &str, digest: &str) -> String {
    let language = Language::for_path(path).map_or("", Language::name);
    format!("{digest} {language}")
}

fn project_of(tx: &Connection, workspace_id: &str) -> rusqlite::Result<i64> {
    tx.prepare_cached("SELECT project FROM roots WHERE workspace_id = ?1")?
        .query_row([workspace_id], |r| r.get(0))
}

fn known_content(
    tx: &Connection,
    project: i64,
    key: &str,
) -> rusqlite::Result<Option<(i64, bool)>> {
    tx.prepare_cached("SELECT id, partial FROM contents WHERE project = ?1 AND key = ?2")?
        .query_row(params![project, key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}

pub(super) fn add_file_and_say_if_known(
    tx: &Connection,
    workspace_id: &str,
    path: &str,
    digest: &str,
    dirty: bool,
) -> Result<bool, Failure> {
    let known = known_content(
        tx,
        project_of(tx, workspace_id)?,
        &content_key(path, digest),
    )?;
    let (content, partial) = known.unzip();
    tx.prepare_cached(
        "INSERT INTO files(workspace_id, path, scan_digest, dirty, digest, partial, content, baseline)
         VALUES (?1, ?2, ?3, ?4, iif(?5 IS NULL, NULL, ?3), ?6, ?5, iif(?6, NULL, ?5))",
    )?
    .execute(params![
        workspace_id,
        path,
        digest,
        dirty,
        content,
        partial.unwrap_or_default()
    ])?;
    Ok(known.is_some())
}

/// The row of `contents` for these bytes read as this language, written with
/// its definitions and mentions when no checkout of the project had it yet.
fn content_of(
    tx: &Connection,
    project: i64,
    key: &str,
    file: &super::parse::ParsedFile,
) -> Result<i64, Failure> {
    if let Some((id, _)) = known_content(tx, project, key)? {
        return Ok(id);
    }
    tx.prepare_cached(
        "INSERT INTO contents(project, key, partial, sha256) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![project, key, file.graph.partial, file.sha256])?;
    let id = tx.last_insert_rowid();
    let mut names: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for reference in &file.graph.references {
        names
            .entry(&reference.name)
            .or_default()
            .push(reference.line);
    }
    let mut insert = tx.prepare_cached("INSERT INTO mentions VALUES (?1, ?2, ?3, ?4)")?;
    for (name, lines) in names {
        insert.execute(params![name, project, id, serde_json::to_string(&lines)?])?;
    }
    let mut insert = tx.prepare_cached(
        "INSERT INTO symbols VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    for (place, (symbol, body)) in (0_u32..).zip(file.graph.symbols.iter().zip(&file.bodies)) {
        insert.execute(params![
            symbol.name,
            project,
            id,
            place,
            symbol.kind.name(),
            symbol.line,
            symbol.end_line,
            symbol.signature,
            symbol.exported,
            body,
            symbol.block_digest.as_ref().filter(|_| symbol.exported)
        ])?;
    }
    Ok(id)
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
        let mut connection = writer(path)?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA {
            drop(connection);
            for end in ["-wal", "-shm"] {
                let mut file = path.as_os_str().to_owned();
                file.push(end);
                match fs::remove_file(file) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error.into());
                    }
                    _ => {}
                }
            }
            fs::File::create(path)?;
            connection = writer(path)?;
            let tx = connection.transaction()?;
            tx.execute_batch(TABLES)?;
            tx.pragma_update(None, "user_version", SCHEMA)?;
            tx.commit()?;
        }
        connection.execute("DELETE FROM scan_summary", [])?;
        Ok(Self::on(connection))
    }

    #[cfg(test)]
    pub(crate) fn read_through(self, by: impl FnOnce(Connection) -> Connection) -> Self {
        let connection = by(self.connection);
        Self { connection, ..self }
    }

    fn on(connection: Connection) -> Self {
        Self {
            connection,
            checkpoint_pending: false,
            log_held: false,
            files_per_pass: usize::MAX,
            settled: HashMap::new(),
            complete: false,
            left: BTreeSet::new(),
            came: HashMap::new(),
            watched: Default::default(),
            unfinished: false,
            misnamed: Vec::new(),
        }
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
        Ok(Self::on(connection))
    }

    /// The exported symbols of the last version of `path` that parsed
    /// cleanly, and that version's digest. Interface comparisons start from
    /// here, so a partial parse in between cannot hide a removal.
    pub(super) fn baseline(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<Option<(String, FileGraph)>, Failure> {
        let clean: Option<(i64, String)> = self.query_opt(
            "SELECT c.id, c.key FROM files f JOIN contents c ON c.id = f.baseline
             WHERE f.workspace_id = ?1 AND f.path = ?2",
            params![workspace_id, path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let Some((content, key)) = clean else {
            return Ok(None);
        };
        let symbols = self.query_all(
            "SELECT name, kind, signature, block_digest, line, end_line FROM symbols
             WHERE content = ?1 AND exported = 1 ORDER BY place",
            [content],
            |r| {
                Ok(Symbol {
                    name: r.get(0)?,
                    kind: SymbolKind::parse(&r.get::<_, String>(1)?)
                        .unwrap_or(SymbolKind::Function),
                    line: r.get(4)?,
                    end_line: r.get(5)?,
                    signature: r.get(2)?,
                    exported: true,
                    bytes: 0..0,
                    block: None,
                    block_digest: r.get(3)?,
                })
            },
        )?;
        let digest = key.split(' ').next().unwrap_or_default().to_owned();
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
            .filter_map(|change| {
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
                    Change::Added => return None,
                };
                let arity = |sig| number.is_none().then(|| counts(sig)).flatten();
                Some(InterfaceChange {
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
                })
            })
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
        Ok(Some(Notice {
            unwatched: false,
            path: path.into(),
            pass: 0,
            before_digest,
            digest,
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

    pub(super) fn bring_back(
        &self,
        workspace_id: &str,
        files: &BTreeMap<String, String>,
    ) -> Result<bool, Failure> {
        let aside = aside(workspace_id);
        let any = "SELECT EXISTS (SELECT 1 FROM files WHERE workspace_id = ?1)";
        let waited = self.connection.query_row(any, [&aside], |row| row.get(0))?;
        if waited {
            let there: Vec<_> = files.keys().collect();
            let tx = self.connection.unchecked_transaction()?;
            carry(&tx, &aside, workspace_id, &serde_json::to_string(&there)?)?;
            tx.commit()?;
        }
        Ok(waited)
    }

    pub(super) fn new_is_unread(
        &self,
        workspace_id: &str,
        scan: &ScanView,
    ) -> Result<bool, Failure> {
        if !scan.reads_on {
            return Ok(false);
        }
        let source = |path: &&String| Language::for_path(path).is_some();
        let unread: Vec<_> = scan.unobserved.iter().filter(source).collect();
        let found = self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM json_each(?2) WHERE NOT EXISTS
                 (SELECT 1 FROM files WHERE workspace_id = ?1 AND path = value))",
            params![workspace_id, serde_json::to_string(&unread)?],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// It moved whole (roadmap D7) if no other file with its content is gone or came.
    pub(super) fn tell_gone(
        &self,
        workspace_id: &str,
        scan: &ScanView,
        came: Option<&BTreeSet<String>>,
    ) -> Result<Vec<Notice>, Failure> {
        let aside = aside(workspace_id);
        let gone: Vec<(String, Option<i64>, bool, bool)> = self.query_all(
            "SELECT path, iif(content IS baseline, content, NULL), dirty, scan_digest = ''
             FROM files WHERE workspace_id = ?1 ORDER BY path",
            [&aside],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let mut alike: BTreeMap<i64, usize> = BTreeMap::new();
        for content in gone.iter().filter_map(|(_, content, ..)| *content) {
            *alike.entry(content).or_default() += 1;
        }
        let mut notices = Vec::new();
        for (path, content, dirty, had_twin) in &gone {
            let Some(baseline) = self.baseline(&aside, path)? else {
                continue;
            };
            let mut to: Vec<String> = match content {
                Some(content)
                    if alike.get(content) == Some(&1) && (came.is_some() || !had_twin) =>
                {
                    self.query_all(
                        "SELECT path FROM files WHERE content = ?1 AND workspace_id = ?2",
                        params![content, workspace_id],
                        |row| row.get(0),
                    )?
                }
                _ => Vec::new(),
            };
            to.retain(|path| came.is_none_or(|came| came.contains(path)));
            if let [to] = to.as_slice() {
                notices.extend(self.moved_notice(&aside, path, to, baseline)?);
            } else if *dirty || scan.missing.contains(path) {
                let deleted = ("deleted".into(), &FileGraph::default());
                notices.extend(self.notice(&aside, path, baseline, deleted)?);
            }
        }
        let tx = self.connection.unchecked_transaction()?;
        delete_workspaces(&tx, &[aside])?;
        tx.commit()?;
        Ok(notices)
    }

    /// The notice for a file moved whole from `from` to `to`: exported
    /// definitions, or a private one when none are exported, or the file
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
            self.symbols_in(workspace_id, from)?
                .into_iter()
                .filter(|s| {
                    !s.exported
                        && s.signature.len() <= 256
                        && !s.signature.chars().any(char::is_control)
                        && seen.insert((s.name.clone(), s.kind.clone()))
                })
                .map(|s| (s.name, s.kind, s.signature))
                .take(1)
                .collect()
        };
        if definitions.is_empty() {
            let name = moved_file_name(from);
            definitions.push((name.clone(), "file".into(), name));
        }
        let changes: Vec<InterfaceChange> = definitions
            .into_iter()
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
        Ok(Some(Notice {
            unwatched: false,
            path: to.into(),
            pass: 0,
            digest: format!("moved from {from}"),
            before_digest: digest,
            changes,
        }))
    }

    /// Forget what was indexed for `workspace_id` when its root, registration
    /// revision or repository changed.
    pub(super) fn start_again_at(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
        common_dir: &str,
    ) -> Result<(), Failure> {
        let tx = self.connection.unchecked_transaction()?;
        tx.prepare_cached("INSERT OR IGNORE INTO projects(common_dir) VALUES (?1)")?
            .execute([common_dir])?;
        let project: i64 = self.query_one(
            "SELECT id FROM projects WHERE common_dir = ?1",
            [common_dir],
            |r| r.get(0),
        )?;
        if self.indexed_as(workspace_id, root, revision)?
            && project_of(&tx, workspace_id)? == project
        {
            return Ok(());
        }
        delete_workspaces(&tx, &[workspace_id.to_owned(), aside(workspace_id)])?;
        tx.execute(
            "REPLACE INTO roots VALUES (?1, ?2, ?3, ?4)",
            params![workspace_id, root.to_string_lossy(), revision, project],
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
}

/// Replace what the index holds of `path` with `file`, its version `digest`.
pub(super) fn write_file(
    tx: &Connection,
    workspace_id: &str,
    path: &str,
    digest: &str,
    file: &super::parse::ParsedFile,
) -> Result<(), Failure> {
    let content = content_of(
        tx,
        project_of(tx, workspace_id)?,
        &content_key(path, digest),
        file,
    )?;
    tx.prepare_cached(
        "UPDATE files SET digest = ?3, partial = ?4, oversize_digest = NULL, content = ?5,
             baseline = iif(?4, baseline, ?5)
         WHERE workspace_id = ?1 AND path = ?2",
    )?
    .execute(params![
        workspace_id,
        path,
        digest,
        file.graph.partial,
        content
    ])?;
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
    let same = match digest.strip_prefix(BLOB) {
        Some(id) => crate::git::observer::blob_id(&bytes, id.len()).as_deref() == Some(id),
        None => crate::ids::sha256::hex(&crate::ids::sha256::digest(&bytes)) == digest,
    };
    (bytes.len() <= max && same).then_some(bytes)
}

fn indexable<'a>(files: impl Iterator<Item = (&'a str, Version)>) -> BTreeMap<String, String> {
    files
        .filter(|(path, v)| v.kind == FileKind::Regular && Language::for_path(path).is_some())
        .filter_map(|(path, v)| Some((path.to_owned(), v.content()?)))
        .collect()
}

/// Unread files kept by path, per workspace. Past this the scan's counts
/// still hold, but those paths are not named.
const MAX_UNREAD: usize = 4096;

/// What the last complete scan listed but the index cannot read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanBlind {
    /// Supported-language files the scan did not read, the first `MAX_UNREAD`
    /// in path order.
    pub unread: BTreeSet<String>,
    pub count: u32,
    pub changed_and_to_be_read: bool,
}

/// One complete scan as the indexer needs it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanView {
    /// The repository's common directory: its worktrees share one index of
    /// names, and no other project's names are read for them.
    pub common_dir: String,
    pub files: BTreeMap<String, String>,
    pub unobserved: BTreeSet<String>,
    pub blind: ScanBlind,
    /// Indexable files differing from `HEAD`, each with its `HEAD` blob if any.
    pub dirty: BTreeMap<String, Option<String>>,
    /// Paths gone from the worktree but still in `HEAD` or the Git index.
    pub missing: BTreeSet<String>,
    pub reads_on: bool,
}

pub(super) fn same_view(a: &Arc<Look>, b: &Arc<Look>) -> bool {
    Arc::ptr_eq(a, b)
        || a.unobserved == b.unobserved
            && a.unread == b.unread
            && a.head_objects == b.head_objects
            && (a.coverage.omitted > 0) == (b.coverage.omitted > 0)
            && a.files == b.files
}

impl ScanView {
    pub fn of(snapshot: &Snapshot) -> Self {
        Self::seen(&snapshot.clone().with(Files::from), None)
    }

    pub(super) fn seen(snapshot: &Look, among: Option<&BTreeSet<String>>) -> Self {
        let mut blind = ScanBlind::default();
        for (path, why) in &snapshot.unread {
            if Language::for_path(path).is_none() {
                continue;
            }
            blind.count += 1;
            blind.changed_and_to_be_read |= *why == Unread::Changed;
            if blind.unread.len() < MAX_UNREAD {
                blind.unread.insert(path.clone());
            }
        }
        let files = match among {
            None => indexable(snapshot.files.iter()),
            Some(among) => {
                let held = |path| Some((path, snapshot.files.get(path)?));
                indexable(among.iter().map(String::as_str).filter_map(held))
            }
        };
        let dirty = snapshot
            .files
            .apart()
            .filter(|(p, v)| v.dirty && files.contains_key(*p))
            .map(|(p, _)| (p.to_owned(), snapshot.head_objects.get(p).cloned()))
            .collect();
        let missing = snapshot
            .files
            .apart()
            .filter(|(_, v)| v.kind == FileKind::Missing)
            .map(|(p, _)| p.to_owned())
            .collect();
        Self {
            common_dir: snapshot.common_dir.clone(),
            files,
            unobserved: snapshot.unobserved.clone(),
            blind,
            dirty,
            missing,
            reads_on: snapshot.coverage.omitted > 0,
        }
    }
}

/// Replace the workspace's record of the files its last scan did not read, rewriting
/// unread rows only when they changed.
pub(super) fn write_scan_blind(
    tx: &Transaction<'_>,
    workspace_id: &str,
    blind: &ScanBlind,
) -> Result<(), Failure> {
    let stored: BTreeSet<String> = tx
        .prepare_cached("SELECT path FROM unread WHERE workspace_id = ?1")?
        .query_map([workspace_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if stored != blind.unread {
        tx.execute("DELETE FROM unread WHERE workspace_id = ?1", [workspace_id])?;
        let mut insert = tx.prepare_cached("INSERT INTO unread VALUES (?1, ?2)")?;
        for path in &blind.unread {
            insert.execute([workspace_id, path])?;
        }
    }
    tx.execute(
        "REPLACE INTO scan_summary VALUES (?1, ?2, ?3)",
        params![workspace_id, blind.count, blind.changed_and_to_be_read],
    )?;
    Ok(())
}
