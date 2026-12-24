//! Whether a push drops commits the remote has, for any number of branches in
//! two Git processes: one says which of the remote's commits are here, one
//! lists the commits the push adds, and each branch is followed through that
//! list from its new commit to the old one (ADR 0007).

use super::push_route::{Update, none};
use crate::{Error, git};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Instant,
};

/// Bytes read of the list of added commits; a longer one is not used.
const LISTED: usize = 16 * 1024 * 1024;

/// The first of `updates` after which the remote no longer has what it had: a
/// tag that moves, or a branch whose new commit does not hold the old one. A
/// commit that is not here counts as lost.
pub(super) fn first_lost<'a, 'b>(
    root: &Path,
    updates: &'b [Update<'a>],
    until: Instant,
) -> Result<Option<&'b Update<'a>>, Error> {
    let moved: Vec<&Update> = updates.iter().filter(|update| moves(update)).collect();
    if let Some(tag) = moved.iter().find(|update| is_tag(update)) {
        return Ok(Some(tag));
    }
    let pairs: Vec<(&str, &str)> = moved.iter().map(|to| (to.old, to.new)).collect();
    for (update, known) in moved.iter().zip(lost(root, &pairs, until)) {
        if known.map_or_else(|| loses(root, update, until), Ok)? {
            return Ok(Some(update));
        }
    }
    Ok(None)
}

/// The same for one update, asked of Git itself.
pub(super) fn loses(root: &Path, update: &Update, until: Instant) -> Result<bool, Error> {
    if !moves(update) || is_tag(update) {
        return Ok(moves(update));
    }
    let args = ["merge-base", "--is-ancestor", update.old, update.new];
    let (status, _) = git::run_with_env(root, &args, &[], until, 4096)?;
    Ok(!status.success())
}

fn moves(update: &Update) -> bool {
    !none(update.old) && !none(update.new) && update.old != update.new
}

fn is_tag(update: &Update) -> bool {
    update.to.starts_with("refs/tags/")
}

/// Whether each new commit lacks its old one, `None` where the two processes
/// do not tell. One pair is quicker to ask of Git itself.
fn lost(root: &Path, pairs: &[(&str, &str)], until: Instant) -> Vec<Option<bool>> {
    let unknown = || vec![None; pairs.len()];
    if pairs.len() < 2 {
        return unknown();
    }
    let asked = |args: &[&str], input: String| {
        let (status, answer) = git::run_with_input(root, args, &[], input, until, LISTED).ok()?;
        let answer = String::from_utf8(answer).ok()?;
        status.success().then_some(answer)
    };
    let olds: String = pairs.iter().map(|(old, _)| format!("{old}\n")).collect();
    let Some(kinds) = asked(&["cat-file", "--batch-check=%(objecttype)"], olds) else {
        return unknown();
    };
    let here: Vec<bool> = kinds.lines().map(|kind| kind == "commit").collect();
    if here.len() != pairs.len() {
        return unknown();
    }
    let known = || pairs.iter().zip(&here).filter(|(_, here)| **here);
    let ends: String = known()
        .map(|((old, new), _)| format!("{new}\n^{old}\n"))
        .collect();
    let Some(listed) = asked(&["rev-list", "--parents", "--stdin"], ends) else {
        return here.iter().map(|here| (!here).then_some(true)).collect();
    };
    let parents: HashMap<&str, Vec<&str>> = listed
        .lines()
        .filter_map(|line| {
            let mut commits = line.split(' ');
            Some((commits.next()?, commits.collect()))
        })
        .collect();
    let follow = |((old, new), here): (&(&str, &str), &bool)| {
        if *here {
            reaches(&parents, old, new).map(|held| !held)
        } else {
            Some(true)
        }
    };
    pairs.iter().zip(&here).map(follow).collect()
}

/// Whether `new` holds `old`, by the commits in `parents`. `None` when the
/// way leaves them elsewhere: that commit is held by another old one, and may
/// hold this one.
fn reaches(parents: &HashMap<&str, Vec<&str>>, old: &str, new: &str) -> Option<bool> {
    let (mut next, mut seen, mut left) = (vec![new], HashSet::new(), false);
    while let Some(commit) = next.pop() {
        if commit == old {
            return Some(true);
        }
        if seen.insert(commit) {
            match parents.get(commit) {
                Some(parents) => next.extend(parents),
                None => left = true,
            }
        }
    }
    (!left).then_some(false)
}

#[cfg(test)]
#[cfg(unix)]
mod tests;
