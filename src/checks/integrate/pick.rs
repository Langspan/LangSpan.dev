//! Named commits replayed onto a tip in the object database, for `ship` and
//! `land COMMIT...` (issues #683 and #725). Each commit is cherry-picked
//! with `git merge-tree` from its own parent, its author and message kept;
//! a commit whose change the tip already has is left out, and one whose
//! parent is the tip so far is kept as it is (issue #1883). Nothing is
//! checked out, and no ref or working tree is read into or changed.

use super::{ConflictFile, Merge, merge_tree, new_commit, text, tree_of};
use std::{path::Path, time::Instant};

/// A named commit and its one parent.
pub(crate) struct Pick {
    pub(crate) commit: String,
    parent: String,
}

/// How replaying the commits ended.
pub(crate) enum Picked {
    /// `tip` holds every change; it is the base when none was new.
    /// `replayed` maps each replayed original commit OID to its picked OID,
    /// the same OID for a commit kept as it is.
    Tip {
        tip: String,
        count: usize,
        replayed: Vec<(String, String)>,
    },
    /// `commit` conflicts with the tip in `paths`; nothing was made.
    Conflict {
        commit: String,
        paths: Vec<String>,
        files: Vec<ConflictFile>,
    },
}

/// Each named commit with its parent, checked before anything is fetched
/// or made: a merge commit or a root commit is refused.
pub(crate) fn picks(
    root: &Path,
    commits: &[String],
    deadline: Instant,
) -> Result<Vec<Pick>, crate::Error> {
    commits
        .iter()
        .map(|name| {
            let commit = super::commit(root, name, deadline)?;
            let line = text(root, &["rev-list", "--parents", "-n", "1", &commit], deadline)?;
            let mut parents = line.split(' ').skip(1);
            match (parents.next(), parents.next()) {
                (Some(parent), None) => Ok(Pick {
                    parent: parent.to_owned(),
                    commit,
                }),
                (None, _) => Err(format!("{name} has no parent; nothing was pushed").into()),
                (Some(_), Some(_)) => Err(format!(
                    "{name} is a merge commit, and only single commits are replayed; name the commits it merged instead. Nothing was pushed"
                )
                .into()),
            }
        })
        .collect()
}

/// Replay `picks`, oldest first, onto `base`.
pub(crate) fn pick_onto(
    root: &Path,
    base: &str,
    picks: &[Pick],
    deadline: Instant,
) -> Result<Picked, crate::Error> {
    let scratch = crate::checks::rewrite::Scratch::new()?;
    let (mut tip, mut count) = (base.to_owned(), 0);
    let mut replayed = Vec::new();
    for pick in picks {
        let tree = match merge_tree(root, &tip, &pick.commit, Some(&pick.parent), deadline)? {
            Merge::Clean(tree) => tree,
            Merge::Conflict { paths, files } => {
                return Ok(Picked::Conflict {
                    commit: pick.commit.clone(),
                    paths,
                    files,
                });
            }
        };
        if tree == tree_of(root, &tip, deadline)? {
            continue;
        }
        if pick.parent == tip {
            tip = pick.commit.clone();
            replayed.push((pick.commit.clone(), tip.clone()));
            count += 1;
            continue;
        }
        let original = crate::checks::rewrite::original(root, &pick.commit, deadline)?;
        let message = scratch.file("message", &original.message)?;
        tip = new_commit(root, &tree, &tip, &message, &original.author, deadline)?;
        replayed.push((pick.commit.clone(), tip.clone()));
        count += 1;
    }
    Ok(Picked::Tip {
        tip,
        count,
        replayed,
    })
}
