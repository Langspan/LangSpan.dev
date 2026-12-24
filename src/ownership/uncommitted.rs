use crate::{
    ids::is_own,
    ownership::journal::{self, Entry},
    regions::line_keys::Lines,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// Whether `session`'s journaled writes of `path` may still be among
/// `changed`, the file's changes from `HEAD` (`None`: not known). A line it
/// added counts while the file adds more copies of it than `me`'s own writes
/// account for, and a line it removed likewise; a write of unknown lines, or
/// changes that cannot be read, may be its work, so it is named.
pub(crate) fn still_changed(
    me: &str,
    session: &str,
    path: &str,
    entries: &[Entry],
    changed: Option<&Lines>,
) -> bool {
    let Some(changed) = changed else {
        return true;
    };
    let mut own: BTreeMap<&str, i64> = BTreeMap::new();
    let mut theirs = (BTreeSet::new(), BTreeSet::new());
    for entry in entries.iter().filter(|entry| entry.path == path) {
        let Some(lines) = &entry.lines else {
            if entry.session_id == session {
                return true;
            }
            continue;
        };
        if is_own(me, &entry.session_id) {
            for key in &lines.added {
                *own.entry(key).or_default() += 1;
            }
            for key in &lines.removed {
                *own.entry(key).or_default() -= 1;
            }
        } else if entry.session_id == session {
            theirs.0.extend(lines.added.iter().map(String::as_str));
            theirs.1.extend(lines.removed.iter().map(String::as_str));
        }
    }
    fn counts(keys: &[String]) -> BTreeMap<&str, i64> {
        let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
        for key in keys {
            *counts.entry(key).or_default() += 1;
        }
        counts
    }
    let net = |key: &str| own.get(key).copied().unwrap_or_default();
    counts(&changed.added)
        .into_iter()
        .any(|(key, count)| theirs.0.contains(key) && count > net(key).max(0))
        || counts(&changed.removed)
            .into_iter()
            .any(|(key, count)| theirs.1.contains(key) && count > (-net(key)).max(0))
}

pub(crate) fn sessions_with_changes(
    state_dir: &Path,
    root: &Path,
    me: &str,
    deadline: Instant,
    session_limit: usize,
    path_limit: usize,
) -> Vec<String> {
    let entries = journal::entries(state_dir, root);
    let writers = journal::writers(&entries);
    if writers
        .keys()
        .all(|session| crate::ids::is_own(me, session))
    {
        return Vec::new();
    }
    let head = crate::git::output(
        root,
        &["rev-parse", "--verify", "-q", "HEAD"],
        deadline,
        256,
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    .filter(|head| !head.is_empty());
    let peers: BTreeSet<&str> = writers
        .iter()
        .filter(|(session, _)| !crate::ids::is_own(me, session))
        .flat_map(|(_, paths)| paths.iter().copied())
        .take(path_limit)
        .collect();
    let peers: Vec<&str> = peers.into_iter().collect();
    let committed = head.as_deref().map_or_else(BTreeMap::new, |head| {
        super::head_files::contents(root, &peers, head, deadline)
    });
    let mut changes: BTreeMap<&str, Option<Lines>> = BTreeMap::new();
    let mut left: BTreeSet<String> = BTreeSet::new();
    for (session, paths) in &writers {
        if crate::ids::is_own(me, session) || left.len() >= session_limit {
            continue;
        }
        for path in paths {
            if !changes.contains_key(path) {
                if changes.len() >= path_limit || Instant::now() >= deadline {
                    break;
                }
                let lines = match committed.get(*path) {
                    Some(before) => before
                        .as_ref()
                        .and_then(|before| journal::lines_since(root, path, before)),
                    None => journal::uncommitted_lines(root, path, head.as_deref(), deadline),
                };
                changes.insert(path, lines);
            }
            let changed = changes.get(path).and_then(Option::as_ref);
            if still_changed(me, session, path, &entries, changed) {
                left.insert((*session).to_owned());
                break;
            }
        }
    }
    left.into_iter().collect()
}

pub(crate) fn credit_adopted<'a>(
    state_dir: &Path,
    root: &Path,
    sources: impl Iterator<Item = &'a str>,
    stay: &[String],
    adopter: &str,
) -> Result<Vec<String>, crate::Error> {
    let mut moved = BTreeSet::new();
    for source in sources {
        moved.extend(journal::reassign(state_dir, root, source, stay, adopter)?);
    }
    Ok(moved.into_iter().collect())
}

const LISTING_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeadlineExceeded;

pub(crate) fn remaining_paths<'a>(
    state_dir: &Path,
    root: &'a Path,
    paths: &[String],
    me: &'a str,
    deadline: Instant,
) -> impl FnMut(&str, &str) -> Result<bool, DeadlineExceeded> + 'a {
    let entries = journal::entries_for(state_dir, root, paths);
    let paths = paths.to_vec();
    let mut differing = None;
    let mut changes = BTreeMap::new();
    move |session, path| {
        if Instant::now() >= deadline {
            return Err(DeadlineExceeded);
        }
        if !entries
            .iter()
            .any(|entry| entry.path == path && entry.session_id == session)
        {
            return Ok(false);
        }
        let differing =
            differing.get_or_insert_with(|| differing_from_head(root, &paths, deadline));
        if Instant::now() >= deadline {
            return Err(DeadlineExceeded);
        }
        if !differing
            .iter()
            .any(|entry| Path::new(entry).starts_with(path))
        {
            return Ok(false);
        }
        if !changes.contains_key(path) {
            let lines = journal::uncommitted_lines(root, path, Some("HEAD"), deadline);
            if Instant::now() >= deadline {
                return Err(DeadlineExceeded);
            }
            changes.insert(path.to_owned(), lines);
        }
        Ok(still_changed(
            me,
            session,
            path,
            &entries,
            changes.get(path).and_then(Option::as_ref),
        ))
    }
}

/// Which of `paths` differ from `HEAD` (untracked included); none if Git times out or errors.
fn differing_from_head(root: &Path, paths: &[String], deadline: Instant) -> Vec<String> {
    let mut args = vec![
        "--literal-pathspecs",
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--no-renames",
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let listing = crate::git::output(root, &args, deadline, LISTING_BYTES).unwrap_or_default();
    listing
        .split(|byte| *byte == 0)
        .filter_map(|entry| Some(String::from_utf8_lossy(entry.get(3..)?).into_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_named_only_while_its_lines_outnumber_this_sessions_copies() {
        let entry = |session: &str, added: &[&str], removed: &[&str], known: bool| Entry {
            session_id: session.into(),
            path: "a.rs".into(),
            at_ms: 1,
            after: langspan_core::FileState::Missing,
            lines: known.then(|| Lines {
                added: added.iter().map(|k| (*k).to_owned()).collect(),
                removed: removed.iter().map(|k| (*k).to_owned()).collect(),
            }),
            partial: false,
            adopted_from: None,
        };
        let changed = |added: &[&str], removed: &[&str]| Lines {
            added: added.iter().map(|k| (*k).to_owned()).collect(),
            removed: removed.iter().map(|k| (*k).to_owned()).collect(),
        };
        let (me, peer) = ("claude-code.b", "claude-code.a");
        let entries = vec![
            entry(peer, &["alice", "}"], &["old"], true),
            entry(me, &["bob", "}"], &[], true),
        ];
        let still = |changed: &Lines| still_changed(me, peer, "a.rs", &entries, Some(changed));
        assert!(!still(&changed(&["bob", "}"], &[])));
        assert!(still(&changed(&["bob", "}", "}"], &[])));
        assert!(still(&changed(&["alice"], &[])));
        assert!(still(&changed(&[], &["old"])));
        assert!(!still_changed(
            me,
            peer,
            "b.rs",
            &entries,
            Some(&changed(&["alice"], &[]))
        ));
        assert!(still_changed(me, peer, "a.rs", &entries, None));
        let unknown = vec![entry(peer, &[], &[], false)];
        assert!(still_changed(
            me,
            peer,
            "a.rs",
            &unknown,
            Some(&changed(&["bob"], &[]))
        ));
    }

    #[test]
    fn remaining_paths_propagates_deadline_exceeded() {
        let dir = std::env::temp_dir();
        let expired = Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        let mut remains = remaining_paths(&dir, &dir, &["a.rs".into()], "me", expired);
        assert_eq!(remains("peer", "a.rs"), Err(DeadlineExceeded));
    }
}
