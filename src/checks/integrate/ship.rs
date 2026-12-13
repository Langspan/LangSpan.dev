//! `langspan ship` (issue #683): put a session's own commits on its
//! pull-request branch, and bring that branch up to date with the default
//! branch, without a checkout. Each commit is cherry-picked in the object
//! database (`git merge-tree`) and the result pushed as a fast-forward:
//! never forced, never to the default branch. The owner's working tree,
//! index, HEAD and branches are not read into or changed.

#[path = "ship_pr.rs"]
mod pr;

use super::{Merge, merge_tree, oid, pick::Picked, remote_tip, revision};
use crate::git;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// What one ship or sync may take: fetches, merges and the push together.
const BUDGET: Duration = Duration::from_secs(300);

/// What `ship` or `ship --sync` did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Shipped {
    /// `commit` is now the remote's `branch`, built on `onto`.
    Pushed {
        branch: String,
        commit: String,
        onto: String,
        new_branch: bool,
        commits: usize,
        #[serde(
            skip_serializing_if = "Option::is_none",
            serialize_with = "pr::serialize"
        )]
        pr: Option<(u64, String, &'static str)>,
    },
    /// The branch already has every change; nothing was pushed.
    NothingToShip {
        branch: String,
        onto: String,
        #[serde(
            skip_serializing_if = "Option::is_none",
            serialize_with = "pr::serialize"
        )]
        pr: Option<(u64, String, &'static str)>,
    },
    /// `commit` (the default branch, for a sync) conflicts in `paths`;
    /// nothing was pushed.
    Conflict {
        branch: String,
        onto: String,
        commit: String,
        paths: Vec<String>,
    },
    /// The remote refused the push; `said` is Git's and the server's text.
    Refused {
        branch: String,
        commit: String,
        said: String,
    },
}

impl Shipped {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Pushed { .. } | Self::NothingToShip { .. } => 0,
            Self::Conflict { .. } | Self::Refused { .. } => 1,
        }
    }
}

/// The branch the remote's `HEAD` names.
pub(crate) fn default_branch(
    root: &Path,
    remote: &str,
    deadline: Instant,
) -> Result<String, crate::Error> {
    let args = ["ls-remote", "--symref", remote, "HEAD"];
    let (status, bytes) = git::run_network_output(root, &args, deadline, 64 * 1024)?;
    status
        .success()
        .then(|| {
            String::from_utf8_lossy(&bytes).lines().find_map(|line| {
                line.strip_prefix("ref: refs/heads/")?
                    .strip_suffix("\tHEAD")
                    .map(str::to_owned)
            })
        })
        .flatten()
        .ok_or_else(|| {
            format!(
                "could not learn {remote}'s default branch (`git ls-remote --symref {remote} HEAD`); nothing was shipped"
            )
            .into()
        })
}

/// The default branch, once `branch` is known not to be it.
fn target(
    root: &Path,
    remote: &str,
    branch: &str,
    deadline: Instant,
) -> Result<String, crate::Error> {
    let (remote, branch) = (revision(remote)?, revision(branch)?);
    let main = default_branch(root, remote, deadline)?;
    if branch == main || branch == "HEAD" || branch.starts_with("refs/") {
        return Err(format!(
            "commits are not shipped to {branch:?}: give the name of a pull-request branch, not the default branch ({main:?}), HEAD or a full ref; to put work on {main:?}, use `langspan land`"
        )
        .into());
    }
    Ok(main)
}

/// Push `commit` to `branch`, never forced.
fn push(
    root: &Path,
    remote: &str,
    branch: &str,
    commit: String,
    onto: String,
    (new_branch, commits): (bool, usize),
    deadline: Instant,
) -> Result<Shipped, crate::Error> {
    let refspec = format!("{commit}:refs/heads/{branch}");
    let (status, said) = git::network(root, &["push", "--quiet", remote, &refspec], deadline)?;
    let branch = branch.into();
    Ok(if status.success() {
        Shipped::Pushed {
            branch,
            commit,
            onto,
            new_branch,
            commits,
            pr: None,
        }
    } else {
        Shipped::Refused {
            branch,
            commit,
            said,
        }
    })
}

/// Cherry-pick `commits`, oldest first, onto the remote's `branch`, or onto
/// its default branch when it has no such branch, and push the result. A
/// commit whose change the branch already has is left out.
pub fn ship(
    root: &Path,
    remote: &str,
    branch: &str,
    commits: &[String],
    pr_request: Option<(&str, &str, Option<&str>)>,
) -> Result<Shipped, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    if commits.is_empty() {
        return Err(
            "name the commits to ship, oldest first: the ones `langspan commit --mine` printed"
                .into(),
        );
    }
    let main = target(root, remote, branch, deadline)?;
    let pr_plan = match pr_request {
        Some((title, body, base)) => Some((
            pr::prepare(root, remote, branch, &main, base, deadline)?,
            title,
            body,
        )),
        None => None,
    };
    let picks = super::pick::picks(root, commits, deadline)?;
    let exists = super::remote_branch_tip(root, remote, branch, deadline)?.is_some();
    let base_branch = if exists { branch } else { &main };
    let onto = format!("{remote}/{base_branch}");
    let base = remote_tip(root, remote, base_branch, deadline)?;
    let (tip, count) = match super::pick::pick_onto(root, &base, &picks, deadline)? {
        Picked::Tip { tip, count, .. } => (tip, count),
        Picked::Conflict { commit, paths, .. } => {
            return Ok(Shipped::Conflict {
                branch: branch.into(),
                onto,
                commit,
                paths,
            });
        }
    };
    if tip == base {
        let pr = match (&pr_plan, exists) {
            (Some((target, title, body)), true) => {
                Some(pr::open_or_update(target, branch, title, body, deadline)?)
            }
            _ => None,
        };
        return Ok(Shipped::NothingToShip {
            branch: branch.into(),
            onto,
            pr,
        });
    }
    match (
        push(root, remote, branch, tip, onto, (!exists, count), deadline)?,
        pr_plan,
    ) {
        (
            Shipped::Pushed {
                branch,
                commit,
                onto,
                new_branch,
                commits,
                ..
            },
            Some((target, title, body)),
        ) => {
            let opened =
                pr::open_or_update(&target, &branch, title, body, deadline).map_err(|e| {
                    format!(
                        "pushed {commit} to {remote}/{branch}, but opening or updating its pull request failed: {e}; rerun the same `langspan ship` command after fixing gh to open or update the pull request without pushing again"
                    )
                })?;
            Ok(Shipped::Pushed {
                branch,
                commit,
                onto,
                new_branch,
                commits,
                pr: Some(opened),
            })
        }
        (shipped, _) => Ok(shipped),
    }
}

/// Merge the remote's default branch into `branch`, from `base` if given; push.
pub fn sync(
    root: &Path,
    remote: &str,
    branch: &str,
    base: Option<&str>,
) -> Result<Shipped, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    let main = target(root, remote, branch, deadline)?;
    if super::remote_branch_tip(root, remote, branch, deadline)?.is_none() {
        return Err(format!(
            "{remote} has no branch {branch}; ship commits to it first. Nothing was pushed"
        )
        .into());
    }
    let head = remote_tip(root, remote, branch, deadline)?;
    let theirs = remote_tip(root, remote, &main, deadline)?;
    let onto = format!("{remote}/{main}");
    if super::is_ancestor(root, &theirs, &head, deadline)? {
        return Ok(Shipped::NothingToShip {
            branch: branch.into(),
            onto,
            pr: None,
        });
    }
    let tree = match merge_tree(root, &head, &theirs, base, deadline)? {
        Merge::Clean(tree) => tree,
        Merge::Conflict { paths, .. } => {
            return Ok(Shipped::Conflict {
                branch: branch.into(),
                onto,
                commit: theirs,
                paths,
            });
        }
    };
    let message = format!("Merge {onto} into {branch}");
    let args = [
        "commit-tree",
        &tree,
        "-p",
        &head,
        "-p",
        &theirs,
        "-m",
        &message,
    ];
    let made = git::output(root, &args, deadline, 128)
        .map_err(|e| format!("{e}; a merge commit needs your Git user.name and user.email"))?;
    let commit = oid(String::from_utf8_lossy(&made).trim().to_owned())?;
    push(root, remote, branch, commit, onto, (false, 1), deadline)
}
