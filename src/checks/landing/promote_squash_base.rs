use super::{MERGED_FIELDS, Merged, deadline, destination, gate, list_pulls};
use crate::{checks::integrate, git};
use std::{path::Path, time::Instant};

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

pub fn integration_branch_sync_base(root: &Path, remote: &str, branch: &str) -> Option<String> {
    let deadline = deadline::fresh_budget();
    let config = gate::read(root, "HEAD", deadline).ok()?;
    if config.onto != branch || config.remote != remote {
        return None;
    }
    let (into, repository, gh) = destination(root, remote, branch, deadline).ok()?;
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
    let merged: Vec<Merged> = list_pulls(
        gh,
        repository,
        into,
        "merged",
        None,
        MERGED_FIELDS,
        deadline,
    )
    .ok()?;
    promoted_commit_tip_lacks_back(root, tip, main, onto, &merged, deadline)
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_squash.rs"]
mod landing_properties;
