//! The files of landings that wait for the line to start again (issue #814,
//! ADR 0054). `checks::landing` writes and runs them; the store reads which
//! sessions have one waiting, so the reader lives in the store, which the
//! landing code already depends on.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const DIRECTORY: &str = "land-queue";
/// The most waiting landings read, and the largest file of one.
const MAX_WAITING: usize = 256;
const MAX_FILE: u64 = 64 * 1024;
const MAX_COMMITS: usize = 512;

/// One landing that waits for the line to start again.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Waiting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) submitted_workspace: Option<String>,
    pub(crate) session: String,
    pub(crate) commits: Vec<String>,
    pub(crate) queued_ms: u64,
}

pub(crate) fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join(DIRECTORY)
}

/// Up to `MAX_WAITING` `.json` files in `directory`.
pub(crate) fn json_files(directory: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(directory) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .take(MAX_WAITING)
        .collect()
}

/// The JSON file at `path` as `T`, when it is a file no bigger than
/// `MAX_FILE`.
pub(crate) fn read_small<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The waiting landings, oldest first, each with its file. A file that is
/// too big, unreadable or not an entry is left alone: it is not ours to
/// delete, and it must not stop the rest.
pub(crate) fn waiting(state_dir: &Path) -> Vec<(PathBuf, Waiting)> {
    let mut found: Vec<(PathBuf, Waiting)> = json_files(&directory(state_dir))
        .into_iter()
        .filter_map(|path| {
            let entry: Waiting = read_small(&path)?;
            (entry.commits.len() <= MAX_COMMITS).then_some((path, entry))
        })
        .collect();
    found.sort_by(|a, b| (a.1.queued_ms, &a.0).cmp(&(b.1.queued_ms, &b.0)));
    found
}

/// The known sessions with a landing waiting from their own workspace.
pub(crate) fn deferred_sessions(
    state_dir: &Path,
    state: &langspan_core::State,
) -> BTreeSet<String> {
    waiting(state_dir)
        .into_iter()
        .filter_map(|(_, entry)| {
            let session = state.sessions().get(entry.session.as_str())?;
            entry
                .submitted_workspace
                .as_ref()
                .is_none_or(|id| *id == session.workspace_id)
                .then_some(entry.session)
        })
        .collect()
}
