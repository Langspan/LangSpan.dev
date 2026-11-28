//! `langspan ship` (issue #683): put a session's own commits on its
//! pull-request branch, and bring that branch up to date with the default
//! branch, without a checkout. Each commit is cherry-picked in the object
//! database (`git merge-tree`) and the result pushed as a fast-forward:
//! never forced, never to the default branch. The owner's working tree,
//! index, HEAD and branches are not read into or changed.

use super::{Merge, merge_tree, new_commit, oid, remote_tip, revision, text, tree_of};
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
    },
    /// The branch already has every change; nothing was pushed.
    NothingToShip { branch: String, onto: String },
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
fn default_branch(root: &Path, remote: &str, deadline: Instant) -> Result<String, crate::Error> {
    let (status, bytes) = git::run_network_output(
        root,
        &["ls-remote", "--symref", remote, "HEAD"],
        deadline,
        64 * 1024,
    )?;
    let listing = String::from_utf8_lossy(&bytes);
    let named = listing.lines().find_map(|line| {
        line.strip_prefix("ref: refs/heads/")?
            .strip_suffix("\tHEAD")
            .map(str::to_owned)
    });
    match named {
        Some(name) if status.success() => Ok(name),
        _ => Err(format!(
            "could not learn {remote}'s default branch (`git ls-remote --symref {remote} HEAD`); nothing was shipped"
        )
        .into()),
    }
}

/// The remote and default branch, once `branch` is known not to be it.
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
    commit: &str,
    deadline: Instant,
) -> Result<Option<String>, crate::Error> {
    let refspec = format!("{commit}:refs/heads/{branch}");
    let (status, said) = git::network(root, &["push", "--quiet", remote, &refspec], deadline)?;
    Ok((!status.success()).then_some(said))
}

/// Cherry-pick `commits`, oldest first, onto the remote's `branch`, or onto
/// its default branch when it has no such branch, and push the result. A
/// commit whose change the branch already has is left out.
pub fn ship(
    root: &Path,
    remote: &str,
    branch: &str,
    commits: &[String],
) -> Result<Shipped, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    if commits.is_empty() {
        return Err(
            "name the commits to ship, oldest first: the ones `langspan commit --mine` printed"
                .into(),
        );
    }
    let main = target(root, remote, branch, deadline)?;
    // Each commit is checked before anything is fetched or made.
    let mut picks = Vec::new();
    for name in commits {
        let commit = super::commit(root, name, deadline)?;
        let parents = text(
            root,
            &["rev-list", "--parents", "-n", "1", &commit],
            deadline,
        )?;
        match parents.split(' ').skip(1).collect::<Vec<_>>().as_slice() {
            [parent] => picks.push((commit, (*parent).to_owned())),
            [] => return Err(format!("{name} has no parent; nothing was shipped").into()),
            _ => {
                return Err(format!(
                    "{name} is a merge commit, and ship replays single commits; name the commits it merged instead. Nothing was shipped"
                )
                .into());
            }
        }
    }
    let exists = super::remote_branch_tip(root, remote, branch, deadline)?.is_some();
    let onto = format!("{remote}/{}", if exists { branch } else { &main });
    let base = remote_tip(root, remote, if exists { branch } else { &main }, deadline)?;
    let scratch = crate::rewrite::Scratch::new()?;
    let (mut tip, mut count) = (base.clone(), 0);
    for (commit, parent) in picks {
        let tree = match merge_tree(root, &tip, &commit, Some(&parent), deadline)? {
            Merge::Clean(tree) => tree,
            Merge::Conflict { paths, .. } => {
                return Ok(Shipped::Conflict {
                    branch: branch.into(),
                    onto,
                    commit,
                    paths,
                });
            }
        };
        if tree == tree_of(root, &tip, deadline)? {
            continue;
        }
        let original = crate::rewrite::original(root, &commit, deadline)?;
        let message = scratch.file("message", &original.message)?;
        tip = new_commit(root, &tree, &tip, &message, &original.author, deadline)?;
        count += 1;
    }
    if tip == base {
        return Ok(Shipped::NothingToShip {
            branch: branch.into(),
            onto,
        });
    }
    Ok(match push(root, remote, branch, &tip, deadline)? {
        Some(said) => Shipped::Refused {
            branch: branch.into(),
            commit: tip,
            said,
        },
        None => Shipped::Pushed {
            branch: branch.into(),
            commit: tip,
            onto,
            new_branch: !exists,
            commits: count,
        },
    })
}

/// Merge the remote's default branch into its `branch` and push the merge.
pub fn sync(root: &Path, remote: &str, branch: &str) -> Result<Shipped, crate::Error> {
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
        });
    }
    let tree = match merge_tree(root, &head, &theirs, None, deadline)? {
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
    let message = format!("Merge {remote}/{main} into {branch}");
    let made = git::output(
        root,
        &[
            "commit-tree",
            &tree,
            "-p",
            &head,
            "-p",
            &theirs,
            "-m",
            &message,
        ],
        deadline,
        128,
    )
    .map_err(|e| format!("{e}; a merge commit needs your Git user.name and user.email"))?;
    let commit = oid(String::from_utf8_lossy(&made).trim().to_owned())?;
    Ok(match push(root, remote, branch, &commit, deadline)? {
        Some(said) => Shipped::Refused {
            branch: branch.into(),
            commit,
            said,
        },
        None => Shipped::Pushed {
            branch: branch.into(),
            commit,
            onto,
            new_branch: false,
            commits: 1,
        },
    })
}
