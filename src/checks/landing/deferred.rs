//! Landings an earlier version held under `land-queue/` until a promotion
//! passed. Nothing runs them now, and each file is its landing's only
//! record: it goes only when a person clears it.

use super::{GIT_BUDGET, gate};
use crate::store::land_queue::{Waiting, directory, json_files, read_small};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

/// One held landing, its commits named as they were when it was held. A file
/// that can't be read has no session and no commits.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Held {
    pub id: String,
    pub file: PathBuf,
    pub session: Option<String>,
    pub commits: Vec<String>,
}

/// The landings held for `workspace`'s integration branch, if `onto` is it.
/// One whose workspace nothing tells is in every workspace's list.
pub fn held(state_dir: &Path, workspace: &str, onto: &str) -> Result<Vec<Held>, crate::Error> {
    let files = json_files(&directory(state_dir));
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces", "sessions"])?;
    let root = state
        .workspaces()
        .get(workspace)
        .map(|w| Path::new(&w.root));
    let config = root.map(|root| gate::read(root, "HEAD", Instant::now() + GIT_BUDGET));
    if config.is_none_or(|config| config.is_ok_and(|config| config.onto != onto)) {
        return Ok(Vec::new());
    }
    let mut held = Vec::new();
    for file in files {
        let entry = read_small::<Waiting>(&file);
        let owner = entry.as_ref().and_then(|entry| {
            let session = state.sessions().get(entry.session.as_str());
            let submitted = entry.submitted_workspace.as_ref();
            submitted.or(session.map(|session| &session.workspace_id))
        });
        if owner.is_none_or(|owner| owner == workspace) {
            let id = file.file_stem().unwrap_or_default().to_string_lossy();
            let id = id.into_owned();
            let (session, commits) = entry.map(|e| (e.session, e.commits)).unzip();
            let commits = commits.unwrap_or_default();
            held.push(Held {
                id,
                file,
                session,
                commits,
            });
        }
    }
    Ok(held)
}

/// One line for a person while held landings are left.
pub fn held_notice(state_dir: &Path) -> Option<String> {
    let count = json_files(&directory(state_dir)).len();
    (count > 0).then(|| format!("An earlier version left {count} held landing(s) that nothing will run. To list them, for each workspace and the branch its .langspan/land.json names: langspan land-queue WORKSPACE --onto BRANCH"))
}
