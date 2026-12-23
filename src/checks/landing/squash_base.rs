//! Where `ship --sync` counts an integration branch's changes from after a
//! squash merge into the default branch left the merged commit off it.

use super::gate;
use crate::{
    checks::integrate,
    git::{self, github},
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const BUDGET: Duration = Duration::from_secs(120);
const MERGED_FIELDS: &str = "headRefName,headRefOid,isCrossRepository,mergedAt,mergeCommit";
/// The most recent pull requests merged into the default branch read.
const MERGED_READ: &str = "100";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Merged {
    head_ref_name: String,
    is_cross_repository: bool,
    head_ref_oid: String,
    merged_at: Option<String>,
    #[serde(default)]
    merge_commit: Option<MergeCommit>,
}

#[derive(Debug, Clone, Deserialize)]
struct MergeCommit {
    oid: String,
}

impl Merged {
    /// A snapshot may advance after creation. Its branch keeps the original
    /// short ID even when GitHub records a different final head.
    fn promotion_branch(&self, onto: &str) -> bool {
        !self.is_cross_repository
            && (self.head_ref_name == onto
                || [("promote/", 12), ("milestone/", 8)]
                    .iter()
                    .any(|(prefix, len)| {
                        self.head_ref_name.strip_prefix(prefix).is_some_and(|id| {
                            id.len() == *len && id.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    }))
    }
}

fn promoted_commit_tip_lacks_back(
    root: &Path,
    tip: &str,
    main: &str,
    onto: &str,
    merged: &[Merged],
    deadline: Instant,
) -> Option<String> {
    let ancestor = |commit: &str, of: &str| {
        integrate::is_ancestor(root, commit, of, deadline).unwrap_or(false)
    };
    let merge_base = git::output(root, &["merge-base", tip, main], deadline, 128).ok()?;
    let merge_base = String::from_utf8_lossy(&merge_base).trim().to_owned();
    let mut promotions: Vec<&Merged> = merged
        .iter()
        .filter(|pr| pr.promotion_branch(onto))
        .collect();
    promotions.sort_by(|a, b| b.merged_at.cmp(&a.merged_at));
    let pending = promotions.into_iter().find(|pr| {
        pr.merge_commit
            .as_ref()
            .is_some_and(|merge| ancestor(&merge.oid, main) && !ancestor(&merge.oid, tip))
    })?;
    let args = ["rev-list", "--parents", "-n", "1", &pending.head_ref_oid];
    let head_and_parents = git::output(root, &args, deadline, 4096).ok()?;
    String::from_utf8_lossy(&head_and_parents)
        .split_whitespace()
        .find(|commit| ancestor(commit, tip))
        .filter(|commit| *commit != merge_base && ancestor(&merge_base, commit))
        .map(str::to_owned)
}

/// The default branch, GitHub repository and `gh` for this remote.
fn destination(
    root: &Path,
    remote: &str,
    onto: &str,
    deadline: Instant,
) -> Option<(String, String, PathBuf)> {
    let into = integrate::ship::default_branch(root, remote, deadline).ok()?;
    if into == onto {
        return None;
    }
    let url_key = format!("remote.{remote}.url");
    let url = git::output(root, &["config", "--get", &url_key], deadline, 4096).ok()?;
    let repository = github::repository(String::from_utf8_lossy(&url).trim())?;
    let gh = github::find(std::env::var_os("PATH").as_deref())?;
    Some((into, repository, gh))
}

pub fn integration_branch_sync_base(root: &Path, remote: &str, branch: &str) -> Option<String> {
    let deadline = Instant::now() + BUDGET;
    let config = gate::read(root, "HEAD", deadline).ok()?;
    if config.onto != branch || config.remote != remote {
        return None;
    }
    let (into, repository, gh) = destination(root, remote, branch, deadline)?;
    let tip = integrate::remote_tip(root, remote, branch, deadline).ok()?;
    let main = integrate::remote_tip(root, remote, &into, deadline).ok()?;
    let github = (gh.as_path(), repository.as_str());
    from_github(root, github, (&into, branch), (&tip, &main), deadline)
}

pub(super) fn from_github(
    root: &Path,
    (gh, repository): (&Path, &str),
    (into, onto): (&str, &str),
    (tip, main): (&str, &str),
    deadline: Instant,
) -> Option<String> {
    let args = [
        "pr",
        "list",
        "-R",
        repository,
        "--base",
        into,
        "--state",
        "merged",
        "--json",
        MERGED_FIELDS,
        "-L",
        MERGED_READ,
    ];
    let call = deadline.min(Instant::now() + github::CALL_LIMIT);
    let merged: Vec<Merged> = serde_json::from_slice(&github::call(gh, &args, call).ok()?).ok()?;
    promoted_commit_tip_lacks_back(root, tip, main, onto, &merged, deadline)
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_squash.rs"]
mod landing_properties;
