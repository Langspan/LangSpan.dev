use crate::{ids::is_own, journal::Entry, regions::line_keys::Lines};
use std::collections::{BTreeMap, BTreeSet};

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
        // The peer's `}` and `old` are committed; the file adds one `}` of
        // this session's and removes nothing the peer removed.
        let entries = vec![
            entry(peer, &["alice", "}"], &["old"], true),
            entry(me, &["bob", "}"], &[], true),
        ];
        let still = |changed: &Lines| still_changed(me, peer, "a.rs", &entries, Some(changed));
        assert!(!still(&changed(&["bob", "}"], &[])));
        // A second `}`, more than this session wrote: maybe the peer's.
        assert!(still(&changed(&["bob", "}", "}"], &[])));
        assert!(still(&changed(&["alice"], &[])));
        assert!(still(&changed(&[], &["old"])));
        // A path the peer did not write, or changes that cannot be read.
        assert!(!still_changed(
            me,
            peer,
            "b.rs",
            &entries,
            Some(&changed(&["alice"], &[]))
        ));
        assert!(still_changed(me, peer, "a.rs", &entries, None));
        // A write of unknown lines may be anywhere.
        let unknown = vec![entry(peer, &[], &[], false)];
        assert!(still_changed(
            me,
            peer,
            "a.rs",
            &unknown,
            Some(&changed(&["bob"], &[]))
        ));
    }
}
