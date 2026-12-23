//! Landings an earlier version held under `land-queue/` until a promotion
//! passed. Nothing runs them now, and each file is its landing's record: it
//! goes once Git shows its commits on the target branch, or when a person
//! clears it.

use super::{GIT_BUDGET, gate, integrate::pick};
use crate::store::land_queue::{Waiting, directory, json_files, read_small};
use std::{path::Path, time::Instant};

/// One held landing. `commits` are full IDs; a name that is not the start of
/// a commit's ID in this checkout stays as typed.
pub struct Held {
    pub id: String,
    pub session: String,
    pub commits: Vec<String>,
}

/// The held landings, for the checkout at `root`. One whose commits the
/// target branch, as last fetched, already has is removed.
pub fn held(state_dir: &Path, root: &Path) -> Result<Vec<Held>, crate::Error> {
    let files = json_files(&directory(state_dir));
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let deadline = Instant::now() + GIT_BUDGET;
    let target = gate::read(root, "HEAD", deadline)
        .map(|config| format!("refs/remotes/{}/{}", config.remote, config.onto))
        .unwrap_or_default();
    let mut left = Vec::new();
    for file in files {
        let mut landed = true;
        let mut full = |name: String| {
            let picks = pick::picks(root, std::slice::from_ref(&name), deadline);
            let commit = picks.ok().and_then(|mut picks| Some(picks.pop()?.commit));
            let Some(commit) = commit.filter(|c| name.len() >= 7 && c.starts_with(&name)) else {
                landed = false;
                return name;
            };
            let missing = ["cherry", &target, &commit, &format!("{commit}^")];
            landed &= crate::git::output(root, &missing, deadline, 4096)
                .is_ok_and(|missing| !missing.starts_with(b"+"));
            commit
        };
        let (session, commits) = match read_small::<Waiting>(&file) {
            Some(entry) => (
                entry.session,
                entry.commits.into_iter().map(&mut full).collect(),
            ),
            None => (
                format!("unknown, {} can't be read", file.display()),
                Vec::new(),
            ),
        };
        if landed && !commits.is_empty() {
            std::fs::remove_file(&file)?;
            continue;
        }
        let id = file.file_stem().unwrap_or_default().to_string_lossy();
        let id = id.into_owned();
        left.push(Held {
            id,
            session,
            commits,
        });
    }
    Ok(left)
}

/// Remove the held landing `id` because a person asked: true if there was one.
pub fn clear_held(state_dir: &Path, id: &str) -> Result<bool, crate::Error> {
    let mut files = json_files(&directory(state_dir)).into_iter();
    match files.find(|file| file.file_stem().is_some_and(|stem| stem == id)) {
        Some(file) => Ok(std::fs::remove_file(file).map(|()| true)?),
        None => Ok(false),
    }
}

/// One line for a person while held landings are left.
pub fn held_notice(state_dir: &Path) -> Option<String> {
    let count = json_files(&directory(state_dir)).len();
    (count > 0).then(|| format!("An earlier version left {count} held landing(s) that nothing will run. To list them and how to land each: langspan land-queue WORKSPACE --onto BRANCH"))
}
