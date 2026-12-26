//! The line journal: which session wrote which lines of an uncommitted file
//! ([ADR 0026](../docs/adr/0026-commit-guard-and-commit-mine.md)).
//!
//! Several sessions in one checkout share one Git index, and a commit takes
//! whole files. The hooks see each write a session makes and attribute it
//! (ADR 0002, ADR 0011); at the same points each write is also kept here,
//! on this machine only: the file, the session, and the keys (truncated
//! SHA-256) of the lines it added and removed, compared with the file just
//! before the write. The commit guard and `langspan commit --mine` match
//! these keys against the lines a commit would take.
//!
//! The "before" of a write is exact or the write's lines are unknown: for an
//! edit tool, the file as the pre-tool hook read it; for a shell command,
//! the content of the version its snapshot recorded (kept here when it was
//! written or seen) or, for a file Git did not list, its `HEAD` content.
//!
//! Layout under `STATE/journal/`: `blobs/<sha256>` (file versions of at most
//! 512 KiB, the "before" of a later write) and `<workspace>/<path>/<entry>` (one
//! entry per write and path, in a directory per path, so that a write hook
//! reads only the entries of the files it writes). Everything is owner-only.
//! Entries expire after a week; `commit --mine` removes the committing
//! session's entries for the files it committed.

use crate::fs::file_state::version_of;
use crate::ids::sha256;
#[cfg(test)]
use crate::regions::line_keys::line_keys;
use crate::regions::line_keys::{Lines, diff_lines, line_key};
use crate::shell::now_ms;
use langspan_core::FileState;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// A larger file's lines are not journaled; it is attributed whole.
pub(crate) const MAX_FILE_BYTES: u64 = 512 * 1024;
/// Entries kept per workspace, and file versions kept in all.
const MAX_ENTRIES: usize = 4096;
const MAX_BLOBS: usize = 4096;
const ENTRY_LIMIT_BYTES: u64 = 512 * 1024;
const WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// A write of more files than this is not journaled.
pub(crate) const MAX_PATHS_PER_WRITE: usize = 64;
/// Pruning runs at most this often.
const PRUNE_EVERY_MS: u64 = 60 * 1000;
/// File versions a shell command's pre-tool hook keeps, at most, in bytes.
const SHELL_KEEP_BYTES: u64 = 4 * 1024 * 1024;

/// One session's write of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub session_id: String,
    pub path: String,
    /// Wall-clock milliseconds, for expiry and for the latest write.
    pub(crate) at_ms: u64,
    /// The file as the write left it.
    pub(crate) after: FileState,
    /// `None` when the file before the write is not known exactly, or the
    /// write changed more than the journal keeps: the session changed this
    /// file, in lines that are not known.
    pub(crate) lines: Option<Lines>,
    /// Only part of the write is this session's: the lines its shell
    /// command reformatted while another session's command could also have
    /// written the file (issue #124). Its lines count; the version it left
    /// is not this session's alone, so it is not among the file's versions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) partial: bool,
    /// Original writer session ID when this entry was credited to `session_id`
    /// by `langspan adopt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) adopted_from: Option<String>,
}

/// Who wrote which lines of one file, from its journal entries: the public
/// reading of the journal (the commit guard, `commit --mine`, and line-level
/// admission build on it).
#[derive(Debug, Default)]
pub(crate) struct FileLines<'a> {
    /// Line key -> sessions whose writes added that line.
    pub(crate) added: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// Line key -> sessions whose writes removed that line.
    pub(crate) removed: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// Sessions that changed the file in lines that are not known.
    pub(crate) unknown: BTreeSet<&'a str>,
    /// Each write: when (wall-clock ms), by whom, and the version it left.
    pub(crate) versions: Vec<(u64, &'a str, &'a FileState)>,
}

/// The entries of a workspace, by file.
pub(crate) fn by_file(entries: &[Entry]) -> BTreeMap<&str, FileLines<'_>> {
    let mut files: BTreeMap<&str, FileLines<'_>> = BTreeMap::new();
    for entry in entries {
        let file = files.entry(entry.path.as_str()).or_default();
        let session = entry.session_id.as_str();
        if !entry.partial {
            file.versions.push((entry.at_ms, session, &entry.after));
        }
        match &entry.lines {
            None => {
                file.unknown.insert(session);
            }
            Some(lines) => {
                for key in &lines.added {
                    file.added.entry(key).or_default().insert(session);
                }
                for key in &lines.removed {
                    file.removed.entry(key).or_default().insert(session);
                }
            }
        }
    }
    files
}

/// One line of a file version and a session whose journaled write added it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WrittenLine {
    /// One-based line number in the version asked about.
    pub(crate) line: usize,
    pub(crate) session_id: String,
    /// When that session last wrote it (wall-clock ms).
    pub(crate) at_ms: u64,
}

/// The lines of `content` (a version of `path`) that journaled writes added,
/// with who wrote each and when, in line order. A line several sessions
/// added appears once per session. Lines no write added are absent.
pub(crate) fn written_lines(entries: &[Entry], path: &str, content: &[u8]) -> Vec<WrittenLine> {
    let mut writers: BTreeMap<&str, BTreeMap<&str, u64>> = BTreeMap::new();
    for entry in entries.iter().filter(|entry| entry.path == path) {
        for key in entry.lines.iter().flat_map(|lines| &lines.added) {
            let at = writers
                .entry(key)
                .or_default()
                .entry(&entry.session_id)
                .or_default();
            *at = (*at).max(entry.at_ms);
        }
    }
    content
        .split_inclusive(|byte| *byte == b'\n')
        .enumerate()
        .flat_map(|(index, line)| {
            let key = line_key(line);
            writers
                .get(key.as_str())
                .into_iter()
                .flatten()
                .map(move |(session, at)| WrittenLine {
                    line: index + 1,
                    session_id: (*session).to_owned(),
                    at_ms: *at,
                })
        })
        .collect()
}

fn root(state_dir: &Path) -> PathBuf {
    state_dir.join("journal")
}

fn blobs(state_dir: &Path) -> PathBuf {
    root(state_dir).join("blobs")
}

/// The directory of one physical workspace's entries.
fn workspace_dir(state_dir: &Path, root_dir: &Path) -> PathBuf {
    let workspace = crate::shell::workspace_identity(root_dir);
    root(state_dir).join(crate::ids::wire_id(
        "journal-by-path",
        &[&workspace.to_string_lossy()],
    ))
}

/// The directory of one file's entries within a workspace's.
fn path_dir(directory: &Path, path: &str) -> PathBuf {
    directory.join(crate::ids::wire_id("journal-path", &[path]))
}

/// One entry file, read within its bound and parsed.
fn read_entry(path: &Path) -> Option<Entry> {
    read_entry_or_unread(path).ok()
}

/// A journal entry a newer LangSpan wrote, skipped with a warning: the file
/// it names and the session that wrote it, whose lines count as no
/// session's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct Unread {
    pub(crate) path: String,
    pub(crate) session_id: String,
}

/// One entry file; when it does not read, what a newer LangSpan's entry
/// names, if it was one.
fn read_entry_or_unread(path: &Path) -> Result<Entry, Option<Unread>> {
    #[cfg(test)]
    ENTRY_READS.with(|reads| reads.set(reads.get() + 1));
    let bytes = read_private(path, ENTRY_LIMIT_BYTES).ok_or(None)?;
    crate::text::read_or_skip(path, &bytes).ok_or_else(|| {
        let raw: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        crate::text::unknown_name(&serde_json::from_value::<Entry>(raw.clone()).err()?)?;
        Some(Unread {
            path: raw.get("path")?.as_str()?.to_owned(),
            session_id: raw.get("session_id")?.as_str()?.to_owned(),
        })
    })
}

#[cfg(test)]
fn entry_of(session: &str, path: &str, at_ms: u64) -> Entry {
    Entry {
        session_id: session.into(),
        path: path.into(),
        at_ms,
        after: version_of(Some(b"x\n")),
        lines: diff_lines(b"", b"x\n"),
        partial: false,
        adopted_from: None,
    }
}

/// Journal a write of `path` by `session` in the workspace at `root`, as
/// the write hooks would: for the tests of the journal's readers.
#[cfg(test)]
pub(crate) fn write_for_test(
    state_dir: &Path,
    root: &Path,
    operation: &str,
    session: &str,
    path: &str,
) {
    write_entry(
        &workspace_dir(state_dir, root),
        operation,
        &entry_of(session, path, now_ms()),
    )
    .unwrap();
}

/// Entry files this thread has read since the last call.
#[cfg(test)]
pub(crate) fn entry_reads() -> usize {
    ENTRY_READS.with(|reads| reads.replace(0))
}

#[cfg(test)]
thread_local! {
    /// Entry files this thread has read, for the tests that pin a write
    /// hook's cost.
    static ENTRY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn err(error: impl std::fmt::Display) -> String {
    format!("journal: {error}")
}

/// Write one entry file whole, in an owner-only directory.
fn write_private(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), crate::Error> {
    crate::fs::local::private_directory_as_store(directory)?;
    crate::fs::local::replace_file_as_store(&directory.join(name), bytes).map_err(Into::into)
}

fn write_unflushed(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), crate::Error> {
    crate::fs::local::private_directory_as_store(directory)?;
    crate::fs::local::replace_file(&directory.join(name), bytes, false).map_err(Into::into)
}

fn read_private(path: &Path, limit: u64) -> Option<Vec<u8>> {
    crate::fs::local::read_private(path, limit).ok().flatten()
}

/// Keep a file version, by its SHA-256, unless it is kept already.
fn keep_blob(state_dir: &Path, content: &[u8]) -> Result<FileState, String> {
    let digest = sha256::hex(&sha256::digest(content));
    let path = blobs(state_dir).join(&digest);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() == content.len() as u64 => {
            let file = crate::fs::local::private_file(&path, true).map_err(err)?;
            if read_private(&path, MAX_FILE_BYTES).is_some_and(|kept| kept != content) {
                write_private(&blobs(state_dir), &digest, content).map_err(err)?;
            }
            let _ = file.set_modified(SystemTime::now());
        }
        Ok(meta) if !meta.is_file() => {
            return Err(err(format!(
                "refusing to use non-regular blob {}",
                path.display()
            )));
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(err(error)),
        _ => {
            if content.len() as u64 <= MAX_FILE_BYTES {
                write_private(&blobs(state_dir), &digest, content).map_err(err)?;
            }
        }
    }
    Ok(FileState::Present {
        digest,
        kind: langspan_core::FileKind::Regular,
    })
}

/// The content of a kept version whose SHA-256 is `digest`, checked.
fn blob(state_dir: &Path, digest: &str) -> Option<Vec<u8>> {
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = read_private(&blobs(state_dir).join(digest), MAX_FILE_BYTES)?;
    (sha256::hex(&sha256::digest(&bytes)) == digest).then_some(bytes)
}

/// The content a journaled write left, empty for a removed file; `None`
/// when its version is no longer kept.
pub(crate) fn kept_version(state_dir: &Path, state: &FileState) -> Option<Vec<u8>> {
    match state {
        FileState::Missing => Some(Vec::new()),
        FileState::Present {
            digest,
            kind: langspan_core::FileKind::Regular,
        } => blob(state_dir, digest),
        FileState::Present { .. } => None,
    }
}

/// A workspace file's content, `Some(None)` when it does not exist, `None`
/// when it is not a regular file within the bound.
pub(crate) fn read_file(root: &Path, path: &str) -> Option<Option<Vec<u8>>> {
    crate::fs::file_state::read_within(root, path, MAX_FILE_BYTES)
}

fn last_edits(state_dir: &Path) -> PathBuf {
    root(state_dir).join("last-edit")
}

fn last_edit_name(state_dir: &Path, root: &Path, path: &str) -> String {
    let workspace = workspace_dir(state_dir, root);
    crate::ids::wire_id("journal-last-edit", &[&workspace.to_string_lossy(), path])
}

pub(crate) fn last_edit(state_dir: &Path, root: &Path, path: &str) -> Option<Entry> {
    read_entry(&last_edits(state_dir).join(last_edit_name(state_dir, root, path)))
        .filter(|entry| entry.path == path)
}

/// Before an edit tool runs: keep the files it names as they are now.
pub fn before_edit(
    state_dir: &Path,
    operation_id: &str,
    session_id: &str,
    root: &Path,
    paths: &[String],
) -> Result<(), crate::Error> {
    let version = |path: &String| {
        let state = match read_file(root, path) {
            Some(Some(bytes)) => {
                let _ = keep_blob(state_dir, &bytes);
                Some(version_of(Some(&bytes)))
            }
            Some(None) => Some(FileState::Missing),
            None => crate::fs::file_state::file_state(root, path),
        };
        (path.clone(), state)
    };
    let before = paths.iter().map(version).collect();
    crate::shell::edit_started(state_dir, operation_id, session_id, root, before)
        .map_err(Into::into)
}

/// Before a shell command runs: keep the content of each changed file its
/// snapshot lists that is not kept yet, within a byte bound and the deadline,
/// so that the command's changes to it can be told line by line.
pub(crate) fn before_shell(
    state_dir: &Path,
    root: &Path,
    snapshot: &crate::shell::Snapshot,
    deadline: Instant,
) {
    let mut kept = 0_u64;
    for (path, entry) in &snapshot.files {
        let FileState::Present { digest, .. } = &entry.state else {
            continue;
        };
        if Instant::now() >= deadline || kept > SHELL_KEEP_BYTES {
            return;
        }
        if fs::symlink_metadata(blobs(state_dir).join(digest)).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        if let Some(Some(bytes)) = read_file(root, path)
            && sha256::hex(&sha256::digest(&bytes)) == *digest
        {
            kept += bytes.len() as u64;
            let _ = keep_blob(state_dir, &bytes);
        }
    }
}

/// Where the content before a write comes from.
pub enum Origin<'a> {
    /// An edit tool call, whose pre-tool hook kept its files.
    Edit { operation_id: &'a str },
    /// A shell command, with its snapshot from before it ran.
    Shell {
        snapshot: &'a crate::shell::Snapshot,
        committed: &'a BTreeMap<String, Option<Vec<u8>>>,
        deadline: Instant,
        /// When the command started (wall-clock ms on this machine).
        started_ms: u64,
    },
}

/// After a write: record what `session_id` changed in each of `paths`, and
/// return how many of them were not recorded.
pub fn record(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    paths: &[String],
    origin: Origin<'_>,
) -> Result<usize, String> {
    record_with_edits(state_dir, root, session_id, paths, origin, &[]).map_err(err)
}

pub(crate) fn record_with_edits(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    paths: &[String],
    origin: Origin<'_>,
    edits: &[(String, crate::regions::Edit)],
) -> Result<usize, crate::Error> {
    let operation = match &origin {
        Origin::Edit { operation_id } => operation_id,
        Origin::Shell { .. } => "",
    };
    let directory = workspace_dir(state_dir, root);
    if paths.len() > MAX_PATHS_PER_WRITE {
        return Ok(paths.len());
    }
    let kept = match origin {
        Origin::Shell { started_ms, .. } => since(entries_for(state_dir, root, paths), started_ms),
        Origin::Edit { .. } => Vec::new(),
    };
    let mut missed = 0;
    for (index, path) in paths.iter().enumerate() {
        if let Origin::Shell { deadline, .. } = &origin
            && Instant::now() >= *deadline
        {
            missed = paths.len() - index;
            break;
        }
        let now = read_file(root, path);
        let marked = marked(state_dir, session_id, &origin, path);
        let is_recorded = || {
            let name = entry_name(session_id, operation, path, "");
            !operation.is_empty() && read_entry(&path_dir(&directory, path).join(name)).is_some()
        };
        if marked.as_ref().is_some_and(|file| file.after.is_some()) || is_recorded() {
            continue;
        }
        let (after, lines, partial) = match now {
            None => {
                let Some(after) = crate::fs::file_state::file_state(root, path) else {
                    continue;
                };
                (after, None, false)
            }
            Some(after) => {
                let start = match &origin {
                    Origin::Edit { .. } => marked
                        .and_then(|file| file.before)
                        .and_then(|before| kept_version(state_dir, &before)),
                    Origin::Shell {
                        snapshot,
                        committed,
                        deadline,
                        ..
                    } => match committed.get(path) {
                        Some(content) => content.clone(),
                        None => shell_before(state_dir, root, snapshot, path, *deadline),
                    },
                };
                if let Some(bytes) = &after {
                    let _ = keep_blob(state_dir, bytes);
                }
                let after_bytes = after.as_deref().unwrap_or_default();
                let edit = edits
                    .iter()
                    .find(|(key, _)| key == path)
                    .map(|(_, edit)| edit);
                let (lines, partial) = start.map_or((None, false), |start| {
                    crate::regions::line_keys::journal_delta(&start, after_bytes, edit)
                });
                (version_of(after.as_deref()), lines, partial)
            }
        };
        let entry = Entry {
            session_id: session_id.into(),
            path: path.clone(),
            at_ms: now_ms(),
            after,
            lines,
            partial,
            adopted_from: None,
        };
        if entry.lines.is_some() && already_credited(&kept, &entry) {
            continue;
        }
        write_entry(&directory, operation, &entry)?;
        if let Ok(bytes) = serde_json::to_vec(&entry) {
            let name = last_edit_name(state_dir, root, path);
            let _ = write_unflushed(&last_edits(state_dir), &name, &bytes);
        }
    }
    prune(state_dir, &directory);
    Ok(missed)
}

fn marked(
    state_dir: &Path,
    session_id: &str,
    origin: &Origin<'_>,
    path: &str,
) -> Option<crate::shell::MarkedFile> {
    let Origin::Edit { operation_id } = origin else {
        return None;
    };
    crate::shell::edit_mark(state_dir, operation_id)
        .filter(|mark| mark.session_id == session_id)?
        .files
        .remove(path)
}

/// Of `entries`, those written at or after `started_ms`: where a credit of
/// a shell command's change by another, overlapping run can be (it ended
/// after this command started). An earlier entry with the same lines is an
/// earlier write, which a revert may have undone since.
fn since(entries: Vec<Entry>, started_ms: u64) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|entry| entry.at_ms >= started_ms)
        .collect()
}

/// Whether `entries` hold a write of `entry`'s session that left its file
/// as `entry` does with the same lines: the same shell change, credited by
/// each of two overlapping runs that both saw it (issue #141). Counted
/// twice, its lines would look like two copies.
fn already_credited(entries: &[Entry], entry: &Entry) -> bool {
    entries.iter().any(|kept| {
        kept.session_id == entry.session_id
            && kept.path == entry.path
            && kept.after == entry.after
            && kept.lines == entry.lines
    })
}

/// A file's content before a shell command, from its snapshot: the version
/// kept for it, or, for a file the snapshot does not list, its `HEAD`
/// content. `None` when that content is not known.
pub(crate) fn shell_before(
    state_dir: &Path,
    root: &Path,
    snapshot: &crate::shell::Snapshot,
    path: &str,
    deadline: Instant,
) -> Option<Vec<u8>> {
    match snapshot.files.get(path) {
        Some(entry) => match &entry.state {
            FileState::Missing => Some(Vec::new()),
            FileState::Present { digest, .. } => blob(state_dir, digest),
        },
        None => head_content(root, path, snapshot.head.as_deref(), deadline),
    }
}

/// Of `paths`, which `session_id`'s shell command changed, those in which it
/// rewrote another session's uncommitted lines: it removed a line that the
/// file gained since `HEAD` and that another session's journaled write
/// added, or may have added (a write whose lines are not known). Such a line
/// was changed by both sessions, so the file is credited to neither (issue
/// #98, ADR 0026). A file where that cannot be told (its content before or
/// now, or in `HEAD`, is not known) is among them when another session wrote
/// it. A file no other session wrote, or one the command only added to, is
/// not.
pub(crate) fn rewrites_others(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    paths: &[String],
    snapshot: &crate::shell::Snapshot,
    deadline: Instant,
) -> Vec<String> {
    let entries = entries_for(state_dir, root, paths);
    let files = by_file(&entries);
    let other = |sessions: &BTreeSet<&str>| {
        sessions
            .iter()
            .any(|session| !crate::ids::is_own(session_id, session))
    };
    paths
        .iter()
        .filter(|path| {
            let Some(file) = files.get(path.as_str()) else {
                return false;
            };
            let unknown = other(&file.unknown);
            if !unknown && !file.added.values().any(other) {
                return false;
            }
            let rewritten = || -> Option<bool> {
                let before = shell_before(state_dir, root, snapshot, path, deadline)?;
                let now = read_file(root, path)?.unwrap_or_default();
                let removed = diff_lines(&before, &now)?.removed;
                if removed.is_empty() {
                    return Some(false);
                }
                let head = head_content(root, path, snapshot.head.as_deref(), deadline)?;
                let uncommitted: BTreeSet<String> =
                    diff_lines(&head, &before)?.added.into_iter().collect();
                Some(removed.iter().any(|key| {
                    uncommitted.contains(key)
                        && (unknown || file.added.get(key.as_str()).is_some_and(other))
                }))
            };
            rewritten().unwrap_or(true)
        })
        .cloned()
        .collect()
}

/// Record each credited part of a shell write of the command started at
/// `started_ms`, as `reformat_authors` found it: a partial entry for that
/// session with those lines, unless an overlapping run credited it already.
pub(crate) fn record_partial(
    state_dir: &Path,
    root: &Path,
    parts: &[(String, String, Lines)],
    started_ms: u64,
) -> Result<usize, String> {
    let directory = workspace_dir(state_dir, root);
    let paths: Vec<String> = parts.iter().map(|(path, _, _)| path.clone()).collect();
    let kept = since(entries_for(state_dir, root, &paths), started_ms);
    let mut recorded = 0;
    for (path, session_id, lines) in parts {
        let Some(after) = crate::fs::file_state::file_state(root, path) else {
            continue;
        };
        let entry = Entry {
            session_id: session_id.clone(),
            path: path.clone(),
            at_ms: now_ms(),
            after,
            lines: Some(lines.clone()),
            partial: true,
            adopted_from: None,
        };
        if already_credited(&kept, &entry) {
            continue;
        }
        write_entry(&directory, "", &entry).map_err(err)?;
        recorded += 1;
    }
    Ok(recorded)
}

/// A file's content in `head` (any commit), empty when it does not have it,
/// `None` when Git cannot say in time or the file is over the bound.
pub(crate) fn head_content(
    root: &Path,
    path: &str,
    head: Option<&str>,
    deadline: Instant,
) -> Option<Vec<u8>> {
    head_blob(root, path, head, deadline).map(Option::unwrap_or_default)
}

/// The lines a workspace file on disk adds to and removes from its version
/// in `head`: its uncommitted change. `None` when either version cannot be
/// read in time and within the bound, or they differ by more than the
/// journal keeps.
pub(crate) fn uncommitted_lines(
    root: &Path,
    path: &str,
    head: Option<&str>,
    deadline: Instant,
) -> Option<Lines> {
    lines_since(root, path, &head_content(root, path, head, deadline)?)
}

/// `uncommitted_lines` of a file whose committed content is `before`.
pub(crate) fn lines_since(root: &Path, path: &str, before: &[u8]) -> Option<Lines> {
    let after = read_file(root, path)?.unwrap_or_default();
    diff_lines(before, &after)
}

/// A file's version in `HEAD` (missing when `HEAD` does not have it), `None`
/// when Git cannot say in time or the file is over the journal's bound.
pub(crate) fn head_state(
    root: &Path,
    path: &str,
    head: Option<&str>,
    deadline: Instant,
) -> Option<FileState> {
    head_blob(root, path, head, deadline).map(|content| version_of(content.as_deref()))
}

/// A file's content in `HEAD`, `Some(None)` when `HEAD` does not have it.
fn head_blob(
    root: &Path,
    path: &str,
    head: Option<&str>,
    deadline: Instant,
) -> Option<Option<Vec<u8>>> {
    let Some(head) = head else {
        return Some(None);
    };
    let listed = crate::git::output(
        root,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "--full-name",
            head,
            "--",
            path,
        ],
        deadline,
        64 * 1024,
    )
    .ok()?;
    if listed.is_empty() {
        return Some(None);
    }
    let (meta, _) = std::str::from_utf8(&listed).ok()?.split_once('\t')?;
    let mut fields = meta.split(' ');
    let (_, kind, oid) = (fields.next()?, fields.next()?, fields.next()?);
    if kind != "blob" {
        return None;
    }
    let bytes = crate::git::output(
        root,
        &["cat-file", "blob", oid],
        deadline,
        MAX_FILE_BYTES as usize,
    )
    .ok()?;
    Some(Some(bytes))
}

fn entry_name(session_id: &str, operation: &str, path: &str, time: &str) -> String {
    crate::ids::wire_id("journal-entry", &[session_id, operation, path, time])
}

fn write_entry(directory: &Path, operation: &str, entry: &Entry) -> Result<(), crate::Error> {
    let time = if operation.is_empty() {
        entry.at_ms.to_string()
    } else {
        String::new()
    };
    let name = entry_name(&entry.session_id, operation, &entry.path, &time);
    let bytes = serde_json::to_vec(entry)?;
    let directory = path_dir(directory, &entry.path);
    // Once more if pruning removed the path's directory as the write began.
    write_private(&directory, &name, &bytes).or_else(|_| write_private(&directory, &name, &bytes))
}

fn modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// Every kept entry file of a directory with its modification time.
fn listing(directory: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .take(MAX_ENTRIES * 2)
        .filter_map(|entry| Some((entry.path(), modified_ms(&entry.metadata().ok()?)?)))
        .collect()
}

/// Every kept entry file of a workspace, across its path directories.
fn workspace_listing(directory: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(paths) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for path in paths.filter_map(Result::ok) {
        if files.len() >= MAX_ENTRIES * 2 {
            break;
        }
        if path.file_type().is_ok_and(|kind| kind.is_dir()) {
            files.extend(listing(&path.path()));
        }
    }
    files
}

/// Drop what is older than a week, then the oldest past the count bounds.
fn prune(state_dir: &Path, directory: &Path) {
    let now = now_ms();
    let recent = fs::metadata(root(state_dir).join(".pruned"))
        .ok()
        .and_then(|m| modified_ms(&m))
        .is_some_and(|t| now.saturating_sub(t) < PRUNE_EVERY_MS);
    if recent {
        return;
    }
    let _ = write_unflushed(&root(state_dir), ".pruned", b"");
    for (mut files, limit, age) in [
        (workspace_listing(directory), MAX_ENTRIES, WEEK_MS),
        (listing(&blobs(state_dir)), MAX_BLOBS, WEEK_MS),
        (listing(&last_edits(state_dir)), MAX_ENTRIES, WEEK_MS),
    ] {
        files.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        for (index, (path, modified)) in files.into_iter().enumerate() {
            if index >= limit || now.saturating_sub(modified) > age {
                let _ = fs::remove_file(path);
            }
        }
    }
    for (path, modified) in listing(directory) {
        if now.saturating_sub(modified) > DAY_MS {
            let _ = fs::remove_dir(path);
        }
    }
    clear_starts_of_0_71(&root(state_dir).join("pre"), now);
}

fn clear_starts_of_0_71(folder: &Path, now: u64) {
    if !fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()) {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let own = name.trim_start_matches('.').starts_with("lsh1-op-");
        let file = entry
            .metadata()
            .ok()
            .filter(|_| own)
            .filter(fs::Metadata::is_file);
        let written = file.as_ref().and_then(modified_ms);
        if written.is_some_and(|at| now.saturating_sub(at) > DAY_MS) {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(folder);
}

/// Every entry kept for the physical workspace at `root`.
pub fn entries(state_dir: &Path, root: &Path) -> Vec<Entry> {
    read_entries(workspace_listing(&workspace_dir(state_dir, root)))
}

/// Every entry kept for the physical workspace at `root`, and those a newer
/// LangSpan wrote, which were skipped.
pub(crate) fn entries_and_unread(state_dir: &Path, root: &Path) -> (Vec<Entry>, Vec<Unread>) {
    let now = now_ms();
    let mut entries = Vec::new();
    let mut unread = Vec::new();
    for (path, modified) in workspace_listing(&workspace_dir(state_dir, root)) {
        if now.saturating_sub(modified) > WEEK_MS {
            continue;
        }
        match read_entry_or_unread(&path) {
            Ok(entry) => entries.push(entry),
            Err(Some(skipped)) => unread.push(skipped),
            Err(None) => {}
        }
    }
    (entries, unread)
}

/// The entries kept for the physical workspace at `root`, newest first, read
/// until `deadline`. `false` with the entries read so far when it passed.
pub(crate) fn entries_until(
    state_dir: &Path,
    root: &Path,
    deadline: Instant,
) -> (Vec<Entry>, bool) {
    let mut files = workspace_listing(&workspace_dir(state_dir, root));
    files.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
    let now = now_ms();
    let mut entries = Vec::new();
    for (path, modified) in files {
        if Instant::now() >= deadline {
            return (entries, false);
        }
        if now.saturating_sub(modified) <= WEEK_MS
            && let Some(entry) = read_entry(&path)
        {
            entries.push(entry);
        }
    }
    (entries, true)
}

/// The entries kept for `paths` of the physical workspace at `root`: a write
/// hook's lookup, which reads no other file's entries.
pub(crate) fn entries_for(state_dir: &Path, root: &Path, paths: &[String]) -> Vec<Entry> {
    let directory = workspace_dir(state_dir, root);
    let unique: BTreeSet<&String> = paths.iter().collect();
    unique
        .into_iter()
        .flat_map(|path| {
            read_entries(listing(&path_dir(&directory, path)))
                .into_iter()
                .filter(move |entry| &entry.path == path)
        })
        .collect()
}

fn read_entries(files: Vec<(PathBuf, u64)>) -> Vec<Entry> {
    let now = now_ms();
    files
        .into_iter()
        .filter(|(_, modified)| now.saturating_sub(*modified) <= WEEK_MS)
        .filter_map(|(path, _)| read_entry(&path))
        .collect()
}

/// Remove the entries of `sessions` for `paths`: their lines are committed.
pub(crate) fn forget(
    state_dir: &Path,
    root: &Path,
    sessions: &BTreeSet<String>,
    paths: &BTreeSet<String>,
) {
    forget_where(state_dir, root, sessions, paths, |_| true);
}

/// As `forget`, for entries written at or before `until_ms` only: a commit
/// that read the journal at that point leaves later writes their claims.
pub(crate) fn forget_until(
    state_dir: &Path,
    root: &Path,
    sessions: &BTreeSet<String>,
    paths: &BTreeSet<String>,
    until_ms: u64,
) {
    forget_where(state_dir, root, sessions, paths, |entry| {
        entry.at_ms <= until_ms
    });
}

fn forget_where(
    state_dir: &Path,
    root: &Path,
    sessions: &BTreeSet<String>,
    paths: &BTreeSet<String>,
    keep_out: impl Fn(&Entry) -> bool,
) {
    let directory = workspace_dir(state_dir, root);
    for path in paths {
        for (file, _) in listing(&path_dir(&directory, path)) {
            if read_entry(&file).is_some_and(|entry| {
                sessions.contains(&entry.session_id) && &entry.path == path && keep_out(&entry)
            }) {
                let _ = fs::remove_file(file);
            }
        }
    }
}

/// After a commit took part of `path`: drop `committed`'s lines, counted
/// as multisets, from the entries of `sessions` for it, so they claim only
/// the lines still uncommitted (review of #695). An entry left with no line
/// goes, and so does one that cannot be rewritten: a stale claim could take
/// another session's copy of a committed line. One with lines not known
/// stays as it is.
pub(crate) fn discount(
    state_dir: &Path,
    root: &Path,
    sessions: &BTreeSet<String>,
    path: &str,
    committed: &Lines,
) {
    let mut added = committed.added.clone();
    let mut removed = committed.removed.clone();
    let directory = path_dir(&workspace_dir(state_dir, root), path);
    let mut rewritten = Vec::new();
    for (file, modified) in listing(&directory) {
        let Some(mut entry) = read_entry(&file) else {
            continue;
        };
        if !sessions.contains(&entry.session_id) || entry.path != path {
            continue;
        }
        let Some(lines) = entry.lines.as_mut() else {
            continue;
        };
        let before = (lines.added.len(), lines.removed.len());
        take_out(&mut lines.added, &mut added);
        take_out(&mut lines.removed, &mut removed);
        if before == (lines.added.len(), lines.removed.len()) {
            continue;
        }
        let kept = !lines.added.is_empty() || !lines.removed.is_empty();
        match serde_json::to_vec(&entry) {
            Ok(bytes) if kept => rewritten.push((file, bytes, written_at(modified))),
            _ => {
                let _ = fs::remove_file(file);
            }
        }
    }
    if crate::fs::local::replace_all(&rewritten).is_err() {
        for (file, ..) in rewritten {
            let _ = fs::remove_file(file);
        }
    }
}

/// Remove from `keys` each key of `taken`, once per copy, and those removed
/// from `taken`.
fn take_out(keys: &mut Vec<String>, taken: &mut Vec<String>) {
    keys.retain(|key| match taken.iter().position(|t| t == key) {
        Some(at) => {
            taken.swap_remove(at);
            false
        }
        None => true,
    });
}

/// The sessions that wrote `entries`, with the paths each wrote.
pub(crate) fn writers(entries: &[Entry]) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut writers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for entry in entries {
        writers
            .entry(entry.session_id.as_str())
            .or_default()
            .insert(entry.path.as_str());
    }
    writers
}

/// Credit `from`'s entries (and its subagents') in the physical workspace at
/// `root` to `to`: an adoption (issue #161). The entries of a subagent in
/// `live` (one that has not ended, or that another session adopted) and of
/// its own subagents stay where they are. Each
/// entry keeps its file name and modification time, so it expires when it
/// would have, and a retry finds nothing left to move. Returns the paths of
/// the entries moved.
pub(crate) fn reassign(
    state_dir: &Path,
    root: &Path,
    from: &str,
    live: &[String],
    to: &str,
) -> Result<BTreeSet<String>, String> {
    let directory = workspace_dir(state_dir, root);
    let mut moved = BTreeSet::new();
    let mut rewritten = Vec::new();
    for (file, modified) in workspace_listing(&directory) {
        let Some(mut entry) = read_entry(&file) else {
            continue;
        };
        if !crate::ids::is_own(from, &entry.session_id)
            || live
                .iter()
                .any(|running| crate::ids::is_own(running, &entry.session_id))
        {
            continue;
        }
        entry
            .adopted_from
            .get_or_insert_with(|| entry.session_id.clone());
        entry.session_id = to.to_owned();
        let bytes = serde_json::to_vec(&entry).map_err(err)?;
        rewritten.push((file, bytes, written_at(modified)));
        moved.insert(entry.path);
    }
    crate::fs::local::replace_all(&rewritten).map_err(err)?;
    Ok(moved)
}

fn written_at(modified_ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(modified_ms)
}

/// Whether `session_id` was already told about `fingerprint`; if not, it is
/// remembered as told.
pub(crate) fn told(state_dir: &Path, session_id: &str, fingerprint: &str) -> bool {
    let directory = root(state_dir).join("held");
    let name = crate::ids::wire_id("journal-held", &[session_id]);
    let mut known: Vec<String> = read_private(&directory.join(&name), 64 * 1024)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if known.iter().any(|seen| seen == fingerprint) {
        return true;
    }
    known.insert(0, fingerprint.to_owned());
    known.truncate(64);
    if let Ok(bytes) = serde_json::to_vec(&known) {
        let _ = write_private(&directory, &name, &bytes);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_adds_and_removes_lines_as_multisets() {
        let lines = diff_lines(b"a\nb\nc\n", b"a\nB\nc\nd").unwrap();
        let mut added = vec![line_key(b"B\n"), line_key(b"d")];
        added.sort();
        assert_eq!(lines.added, added);
        assert_eq!(lines.removed, vec![line_key(b"b\n")]);
        let moved = diff_lines(b"a\nb\n", b"b\na\n").unwrap();
        assert!(moved.added.is_empty() && moved.removed.is_empty());
        let repeated = diff_lines(b"}\n", b"}\n}\n").unwrap();
        assert_eq!(repeated.added, vec![line_key(b"}\n")]);
    }

    #[test]
    fn written_lines_say_who_wrote_each_line_of_a_version_and_when() {
        let entry = |session: &str, at_ms, before: &[u8], after: &[u8]| Entry {
            session_id: session.into(),
            path: "f".into(),
            at_ms,
            after: version_of(Some(after)),
            lines: diff_lines(before, after),
            partial: false,
            adopted_from: None,
        };
        let entries = vec![
            entry("a", 1, b"x\ny\n", b"x\nA\ny\n"),
            entry("b", 2, b"x\nA\ny\n", b"x\nA\ny\nB\n"),
            entry("a", 3, b"", b"z\n"),
        ];
        let lines = written_lines(&entries, "f", b"x\nA\ny\nB\n");
        let found: Vec<(usize, &str, u64)> = lines
            .iter()
            .map(|l| (l.line, l.session_id.as_str(), l.at_ms))
            .collect();
        assert_eq!(found, vec![(2, "a", 1), (4, "b", 2)]);
        assert!(written_lines(&entries, "other", b"A\n").is_empty());
        let files = by_file(&entries);
        assert_eq!(files["f"].versions.len(), 3);
        assert!(files["f"].added[line_key(b"B\n").as_str()].contains("b"));
    }

    /// A state directory and a workspace root, removed when dropped.
    struct Dirs {
        base: PathBuf,
        state: PathBuf,
        root: PathBuf,
    }

    impl Dirs {
        fn new(name: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("ls-journal-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            let (state, root) = (base.join("state"), base.join("root"));
            fs::create_dir_all(&root).unwrap();
            crate::fs::local::private_directory(&state).unwrap();
            Self { base, state, root }
        }
    }

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn failed_discount_discards_the_stale_claim() {
        let dirs = Dirs::new("discount");
        let mut entry = entry_of("a", "file", now_ms());
        entry.lines = diff_lines(b"", b"one\ntwo\n");
        write_entry(&workspace_dir(&dirs.state, &dirs.root), "op", &entry).unwrap();
        assert_eq!(entries(&dirs.state, &dirs.root).len(), 1);
        crate::fs::local::FAIL_SYNC_DIR.set(Some(false));
        discount(
            &dirs.state,
            &dirs.root,
            &BTreeSet::from(["a".into()]),
            "file",
            &diff_lines(b"", b"one\n").unwrap(),
        );
        assert_eq!(crate::fs::local::FAIL_SYNC_DIR.get(), None);
        assert!(entries(&dirs.state, &dirs.root).is_empty());
    }

    #[test]
    fn an_adoption_credits_the_ended_sessions_and_its_subagents_entries_keeping_their_age() {
        let dirs = Dirs::new("reassign");
        let directory = workspace_dir(&dirs.state, &dirs.root);
        let now = now_ms();
        for (operation, session, path) in [
            ("op-1", "a", "src/one.rs"),
            ("op-2", "a.helper", "src/two.rs"),
            ("op-3", "ab", "src/one.rs"),
            ("op-4", "c", "src/one.rs"),
        ] {
            write_entry(&directory, operation, &entry_of(session, path, now)).unwrap();
        }
        let ages = |dirs: &Dirs| {
            let mut ages: Vec<u64> = workspace_listing(&workspace_dir(&dirs.state, &dirs.root))
                .into_iter()
                .map(|(_, modified)| modified)
                .collect();
            ages.sort();
            ages
        };
        let before = ages(&dirs);
        let moved = reassign(&dirs.state, &dirs.root, "a", &[], "b").unwrap();
        assert_eq!(
            moved,
            BTreeSet::from(["src/one.rs".to_owned(), "src/two.rs".to_owned()])
        );
        let mut owners: Vec<(String, String)> = entries(&dirs.state, &dirs.root)
            .into_iter()
            .map(|entry| (entry.session_id, entry.path))
            .collect();
        owners.sort();
        let owned = |session: &str, path: &str| (session.to_owned(), path.to_owned());
        assert_eq!(
            owners,
            vec![
                owned("ab", "src/one.rs"),
                owned("b", "src/one.rs"),
                owned("b", "src/two.rs"),
                owned("c", "src/one.rs"),
            ]
        );
        assert_eq!(ages(&dirs), before, "entries expire when they would have");
        assert!(
            reassign(&dirs.state, &dirs.root, "a", &[], "b")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn what_edits_started_from_in_0_71_goes_and_nothing_else_does() {
        let dirs = Dirs::new("old-starts");
        let old = root(&dirs.state).join("pre");
        let kept = dirs.root.join("kept");
        let own = "lsh1-op-0123456789abcdef0123456789abcdef";
        let prune_now = || {
            let _ = fs::remove_file(root(&dirs.state).join(".pruned"));
            prune(&dirs.state, &workspace_dir(&dirs.state, &dirs.root));
        };
        let leave = |place: PathBuf| {
            fs::write(&place, "{}").unwrap();
            let days = SystemTime::now() - Duration::from_millis(2 * DAY_MS);
            fs::File::open(place).unwrap().set_modified(days).unwrap();
        };
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&kept).unwrap();
        leave(kept.join(own));
        leave(old.join(own));
        leave(old.join(format!(".{own}.tmp-1-2")));
        leave(old.join("notes.txt"));
        fs::write(old.join(format!("{own}-of-today")), "{}").unwrap();
        std::os::unix::fs::symlink(kept.join(own), old.join("lsh1-op-link")).unwrap();
        prune_now();
        let mut left: Vec<_> = fs::read_dir(&old)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [&format!("{own}-of-today"), "lsh1-op-link", "notes.txt"]
        );
        for name in left {
            fs::remove_file(old.join(name)).unwrap();
        }
        prune_now();
        assert!(!old.exists());
        std::os::unix::fs::symlink(&kept, &old).unwrap();
        prune_now();
        assert!(kept.join(own).exists() && old.is_symlink());
    }

    fn ten_entries(name: &str) -> (Dirs, PathBuf) {
        let dirs = Dirs::new(name);
        let directory = workspace_dir(&dirs.state, &dirs.root);
        for n in 0..10 {
            let entry = entry_of("a", &format!("f{n}"), now_ms());
            write_entry(&directory, "op", &entry).unwrap();
        }
        crate::fs::local::disk_flushes();
        (dirs, directory)
    }

    #[test]
    fn the_disk_is_flushed_as_often_for_ten_entries_as_for_one() {
        let (dirs, _) = ten_entries("flush-once");
        let moved = reassign(&dirs.state, &dirs.root, "a", &[], "b").unwrap();
        assert_eq!(moved.len(), 10);
        assert_eq!(crate::fs::local::disk_flushes(), 2);
        assert!(
            entries(&dirs.state, &dirs.root)
                .iter()
                .all(|entry| entry.session_id == "b")
        );
    }

    #[test]
    fn an_adoption_that_stops_in_the_middle_moves_no_entry() {
        use std::os::unix::fs::PermissionsExt;
        let (dirs, directory) = ten_entries("stops");
        let (last, _) = workspace_listing(&directory).pop().unwrap();
        let folder = last.parent().unwrap();
        let allow = |mode| fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o500);
        let stopped = reassign(&dirs.state, &dirs.root, "a", &[], "b");
        allow(0o700);
        assert!(stopped.is_err());
        let kept = entries(&dirs.state, &dirs.root);
        assert_eq!(
            kept.iter().filter(|entry| entry.session_id == "a").count(),
            10
        );
        let moved = reassign(&dirs.state, &dirs.root, "a", &[], "b").unwrap();
        assert_eq!(moved.len(), 10);
    }

    #[test]
    fn files_not_reached_in_time_are_counted_as_not_recorded() {
        let dirs = Dirs::new("late");
        let snapshot = crate::shell::Snapshot {
            head: None,
            branch: None,
            files: BTreeMap::new(),
            warned: false,
            in_progress: false,
        };
        let paths = ["a.txt", "b.txt"].map(String::from);
        let missed = |deadline| {
            let origin = Origin::Shell {
                snapshot: &snapshot,
                committed: &BTreeMap::new(),
                deadline,
                started_ms: 0,
            };
            record(&dirs.state, &dirs.root, "a", &paths, origin).unwrap()
        };
        assert_eq!(missed(Instant::now()), 2);
        assert_eq!(missed(Instant::now() + Duration::from_secs(60)), 0);
    }

    #[test]
    fn a_write_hooks_lookup_reads_only_the_entries_of_its_own_paths() {
        let dirs = Dirs::new("lookup");
        let directory = workspace_dir(&dirs.state, &dirs.root);
        let now = now_ms();
        for index in 0..300 {
            let entry = entry_of("a", &format!("src/m{}.rs", index % 50), now);
            write_entry(&directory, &format!("op-{index}"), &entry).unwrap();
        }
        entry_reads();
        assert!(entries_for(&dirs.state, &dirs.root, &["src/fresh.rs".into()]).is_empty());
        assert_eq!(entry_reads(), 0);
        for index in 0..2 {
            let entry = entry_of("b", "src/fresh.rs", now);
            write_entry(&directory, &format!("fresh-{index}"), &entry).unwrap();
        }
        let paths = ["src/fresh.rs".to_owned(), "src/fresh.rs".to_owned()];
        let found = entries_for(&dirs.state, &dirs.root, &paths);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|e| e.path == "src/fresh.rs" && e.session_id == "b")
        );
        assert_eq!(entry_reads(), 2);
        let sessions = BTreeSet::from(["b".to_owned()]);
        forget(
            &dirs.state,
            &dirs.root,
            &sessions,
            &BTreeSet::from(["src/fresh.rs".to_owned()]),
        );
        assert_eq!(entry_reads(), 2);
        assert!(entries_for(&dirs.state, &dirs.root, &paths[..1]).is_empty());
        assert_eq!(entries(&dirs.state, &dirs.root).len(), 300);
    }

    #[test]
    fn a_read_until_a_deadline_stops_there_and_says_it_is_incomplete() {
        let dirs = Dirs::new("deadline");
        let directory = workspace_dir(&dirs.state, &dirs.root);
        let now = now_ms();
        for index in 0..40 {
            let entry = entry_of("a", &format!("src/m{index}.rs"), now);
            write_entry(&directory, &format!("op-{index}"), &entry).unwrap();
        }
        entry_reads();
        let (found, complete) = entries_until(&dirs.state, &dirs.root, Instant::now());
        assert!(found.is_empty() && !complete);
        assert_eq!(entry_reads(), 0);
        let later = Instant::now() + std::time::Duration::from_secs(60);
        let (found, complete) = entries_until(&dirs.state, &dirs.root, later);
        assert!(complete);
        assert_eq!(found.len(), 40);
        assert_eq!(entry_reads(), 40);
    }

    #[test]
    fn a_change_is_taken_as_credited_already_only_from_since_its_command_started() {
        let written = |session: &str, at_ms| Entry {
            at_ms,
            ..entry_of(session, "f", at_ms)
        };
        let change = written("a", 2_000);
        let kept = since(vec![written("a", 1_500)], 1_000);
        assert!(already_credited(&kept, &change));
        let kept = since(vec![written("a", 900)], 1_000);
        assert!(!already_credited(&kept, &change));
        let kept = since(vec![written("b", 1_500)], 1_000);
        assert!(!already_credited(&kept, &change));
        let mut other = written("a", 1_500);
        other.lines = diff_lines(b"", b"y\n");
        assert!(!already_credited(&[other], &change));
        let mut other = written("a", 1_500);
        other.after = version_of(Some(b"z\n"));
        assert!(!already_credited(&[other], &change));
    }

    #[test]
    fn a_terminator_is_part_of_a_line() {
        assert_ne!(line_key(b"x"), line_key(b"x\n"));
        assert_eq!(line_keys(b"x\ny"), vec![line_key(b"x\n"), line_key(b"y")]);
        assert!(line_keys(b"").is_empty());
    }

    #[test]
    fn concurrent_journal_writes_and_rewrites_keep_mode_and_leave_no_temp_files() {
        let dirs = Dirs::new("durable");
        let directory = workspace_dir(&dirs.state, &dirs.root);
        let now = now_ms();

        std::thread::scope(|scope| {
            for writer in 0..4 {
                let directory = directory.clone();
                scope.spawn(move || {
                    for iter in 0..15 {
                        let entry = entry_of(&format!("s{writer}"), "src/shared.rs", now + iter);
                        write_entry(&directory, "same-op", &entry).unwrap();
                    }
                });
            }
        });

        let moved = reassign(&dirs.state, &dirs.root, "s0", &[], "adopted").unwrap();
        assert!(moved.contains("src/shared.rs"));

        let path_directory = path_dir(&directory, "src/shared.rs");
        for item in fs::read_dir(&path_directory).unwrap() {
            let entry = item.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains(".tmp-"),
                "leftover temp file in journal directory: {name}"
            );
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    entry.metadata().unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
    }

    fn edits(dirs: &Dirs, call: &str, before: &str, after: &str) {
        fs::write(dirs.root.join("f"), before).unwrap();
        before_edit(&dirs.state, call, "s", &dirs.root, &["f".into()]).unwrap();
        leaves(dirs, call, after);
    }

    fn leaves(dirs: &Dirs, call: &str, after: &str) {
        fs::write(dirs.root.join("f"), after).unwrap();
        let origin = Origin::Edit { operation_id: call };
        record(&dirs.state, &dirs.root, "s", &["f".into()], origin).unwrap();
    }

    fn cut_files(directory: &Path, keep: fn(usize) -> usize) {
        let files = listing(directory);
        assert!(!files.is_empty(), "{}", directory.display());
        for (file, _) in files {
            let bytes = fs::read(&file).unwrap();
            fs::write(&file, &bytes[..keep(bytes.len())]).unwrap();
        }
    }

    #[test]
    fn an_edit_flushes_the_version_it_left_and_its_entry_and_nothing_else() {
        let dirs = Dirs::new("flushes");
        edits(&dirs, "1", "a\n", "b\n");
        crate::fs::local::flushes();
        edits(&dirs, "2", "b\n", "c\n");
        assert_eq!(crate::fs::local::flushes(), 4);
    }

    #[test]
    fn a_new_folder_is_flushed_into_the_one_above_it() {
        let dirs = Dirs::new("new-folder");
        edits(&dirs, "1", "a\n", "b\n");
        crate::fs::local::flushes();
        let entry = entry_of("s", "g", now_ms());
        write_entry(&workspace_dir(&dirs.state, &dirs.root), "2", &entry).unwrap();
        assert_eq!(crate::fs::local::flushes(), 3);
    }

    #[test]
    fn a_result_that_comes_after_its_call_was_closed_is_still_recorded() {
        let dirs = Dirs::new("closed");
        fs::write(dirs.root.join("f"), "a\n").unwrap();
        before_edit(&dirs.state, "1", "s", &dirs.root, &["f".into()]).unwrap();
        assert_eq!(crate::shell::close_edits(&dirs.state, "s"), 1);
        leaves(&dirs, "1", "b\n");
        let kept = entries(&dirs.state, &dirs.root);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].lines, diff_lines(b"a\n", b"b\n"));
    }

    #[test]
    fn a_result_told_again_after_a_crash_takes_nothing_written_since() {
        let dirs = Dirs::new("told-again");
        edits(&dirs, "1", "a\n", "b\n");
        let first = entries(&dirs.state, &dirs.root);
        leaves(&dirs, "1", "b\nanother's\n");
        assert_eq!(entries(&dirs.state, &dirs.root), first);
    }

    #[test]
    fn a_record_that_a_power_failure_cut_short_is_not_believed() {
        for keep in [|_| 0, |bytes| bytes / 2, |bytes| bytes - 1] {
            let dirs = Dirs::new("cut");
            let path = ["f".to_owned()];
            let all = || entries_for(&dirs.state, &dirs.root, &path);
            edits(&dirs, "1", "a\n", "b\n");
            before_edit(&dirs.state, "2", "s", &dirs.root, &path).unwrap();
            cut_files(&dirs.state.join("shell/edits/open"), keep);
            leaves(&dirs, "2", "c\n");
            assert_eq!(by_file(&all())["f"].unknown, BTreeSet::from(["s"]));
            cut_files(&blobs(&dirs.state), keep);
            assert!(
                all()
                    .iter()
                    .all(|entry| kept_version(&dirs.state, &entry.after).is_none())
            );
            cut_files(&last_edits(&dirs.state), keep);
            assert_eq!(last_edit(&dirs.state, &dirs.root, "f"), None);
            let entries = path_dir(&workspace_dir(&dirs.state, &dirs.root), "f");
            cut_files(&entries, keep);
            assert_eq!(all(), []);
        }
    }

    #[test]
    fn a_version_the_disk_lost_is_kept_again() {
        let dirs = Dirs::new("blob-torn");
        let content = b"the whole version\n";
        let digest = sha256::hex(&sha256::digest(content));
        for left in [&b""[..], &[0; 18]] {
            keep_blob(&dirs.state, content).unwrap();
            fs::write(blobs(&dirs.state).join(&digest), left).unwrap();
            assert_eq!(blob(&dirs.state, &digest), None);
            keep_blob(&dirs.state, content).unwrap();
            assert_eq!(blob(&dirs.state, &digest).as_deref(), Some(&content[..]));
        }
    }

    #[test]
    fn keep_blob_refuses_symlinks_and_widened_modes() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dirs = Dirs::new("blob-s15");
        let content = b"blob content for s15\n";
        let digest = sha256::hex(&sha256::digest(content));
        let blobs_dir = blobs(&dirs.state);
        crate::fs::local::private_directory(&blobs_dir).unwrap();

        let outside = dirs.root.join("outside.txt");
        fs::write(&outside, b"untouched").unwrap();
        let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&outside)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let blob_path = blobs_dir.join(&digest);
        symlink(&outside, &blob_path).unwrap();
        assert!(
            keep_blob(&dirs.state, content).is_err(),
            "keep_blob must refuse a symbolic-link blob"
        );
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert_eq!(
            fs::metadata(&outside).unwrap().modified().unwrap(),
            past,
            "symlink target mtime must remain untouched"
        );
        fs::remove_file(&blob_path).unwrap();

        keep_blob(&dirs.state, content).unwrap();
        for mode in [0o644_u32, 0o700] {
            fs::set_permissions(&blob_path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(
                keep_blob(&dirs.state, content).is_err(),
                "keep_blob must refuse blob with mode {mode:04o}"
            );
        }
        fs::set_permissions(&blob_path, fs::Permissions::from_mode(0o600)).unwrap();
        keep_blob(&dirs.state, content).unwrap();
    }
}
