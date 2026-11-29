//! A commit that removes lines a live peer added recently (issue #737).
//!
//! The commit guard and `commit --mine` follow lines not yet committed. Once a
//! session commits its lines, `commit --mine` forgets their journal entries,
//! so a later commit by another session that removed them (a stale copy
//! written back, a patch carrying their reverse) went through unremarked.
//! Here the hunks a commit would take are read for lines they remove that a
//! live peer added: in a journaled write still kept, or in a commit it made
//! with `commit --mine` among `HEAD`'s last moves, whose reflog names it.
//! `commit --mine` holds such a commit once, naming the peer; made again, it
//! goes through. A line with little text (a brace, a blank line) does not
//! count, as so many writes add one.

use super::attribution::{is_live, is_own, lines_of};
use super::commit::diff;
use super::commit_diff::{FileDiff, Hunk, body_lines};
use super::commit_mine::{Choice, git_bounded, mine_reflog};
use crate::journal::Entry;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// The moves of `HEAD` read for the commits peers made.
const MAX_MOVES: usize = 64;
/// A removed line counts when its text, trimmed, has at least this many bytes.
const MIN_TEXT: usize = 4;

/// Lines a commit would remove that a live peer added.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Revert {
    pub(crate) path: String,
    pub(crate) lines: String,
    pub(crate) session_id: String,
}

impl Revert {
    pub(super) fn line(&self) -> String {
        format!(
            "  {} ({}): added by session {}",
            self.path, self.lines, self.session_id
        )
    }
}

/// Per path, per line key: the live peers that added that line.
#[derive(Debug, Default)]
pub(super) struct PeerLines(BTreeMap<String, BTreeMap<String, BTreeSet<String>>>);

impl PeerLines {
    fn add(&mut self, path: &str, key: &str, session: &str) {
        self.0
            .entry(path.to_owned())
            .or_default()
            .entry(key.to_owned())
            .or_default()
            .insert(session.to_owned());
    }

    /// The lines of `paths` that live peers of `me` added: in their journaled
    /// writes, and in their `commit --mine` commits among `HEAD`'s last
    /// moves. Lines `me`'s own writes added too are left out.
    pub(super) fn read(
        me: &str,
        root: &Path,
        paths: &[String],
        entries: &[Entry],
        live: &BTreeSet<String>,
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
        let peer = |session: &str| !is_own(me, session) && is_live(live, session);
        let mut lines = Self::default();
        let wanted = |path: &str| paths.iter().any(|p| p == path);
        for entry in entries.iter().filter(|e| wanted(&e.path)) {
            if peer(&entry.session_id) {
                for key in entry.lines.iter().flat_map(|l| &l.added) {
                    lines.add(&entry.path, key, &entry.session_id);
                }
            }
        }
        let limit = format!("-n{MAX_MOVES}");
        let args = [
            "log",
            "--walk-reflogs",
            "--format=%H %gs",
            &limit,
            "HEAD",
            "--",
        ];
        let listed = git_bounded(root, &args, None, deadline, 1024 * 1024)?;
        let mut seen = BTreeSet::new();
        let reflog = mine_reflog("");
        let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
        for line in String::from_utf8_lossy(&listed).lines() {
            let Some((commit, session)) = line
                .split_once(' ')
                .and_then(|(commit, message)| Some((commit, message.strip_prefix(&reflog)?)))
            else {
                continue;
            };
            if !peer(session) || !seen.insert(commit.to_owned()) {
                continue;
            }
            // A root commit has no parent to diff from: nothing to read.
            let Ok(files) = diff(root, &[&format!("{commit}^"), commit], &literal, deadline) else {
                continue;
            };
            for file in files {
                for key in file.hunks.iter().flat_map(|h| &h.added) {
                    lines.add(&file.path, key, session);
                }
            }
        }
        for entry in entries.iter().filter(|e| is_own(me, &e.session_id)) {
            if let Some(keys) = lines.0.get_mut(&entry.path) {
                for key in entry.lines.iter().flat_map(|l| &l.added) {
                    keys.remove(key);
                }
            }
        }
        Ok(lines)
    }
}

/// Of `hunks` of `path`, those that remove a line with enough text that a
/// peer in `peers` added: one `Revert` per hunk and peer.
pub(super) fn reverted<'a>(
    path: &str,
    hunks: impl IntoIterator<Item = &'a Hunk>,
    peers: &PeerLines,
) -> Vec<Revert> {
    let Some(keys) = peers.0.get(path) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for hunk in hunks {
        // A zero-context hunk's body lists its removed lines first.
        let texts = body_lines(&hunk.body);
        let mut sessions = BTreeSet::new();
        for (key, line) in hunk.removed.iter().zip(texts) {
            let text = line.get(1..).unwrap_or_default();
            let text = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
            if text.trim_ascii().len() >= MIN_TEXT
                && let Some(added_by) = keys.get(key)
            {
                sessions.extend(added_by.iter().cloned());
            }
        }
        found.extend(sessions.into_iter().map(|session_id| Revert {
            path: path.to_owned(),
            lines: lines_of(hunk),
            session_id,
        }));
    }
    found
}

/// The lines of live peers that `staged`, the plan of `commit --mine` for
/// `me`, would remove, when `me` has not been held for them already: then
/// none. `Err` says why that could not be read.
pub(super) fn held(
    state_dir: &Path,
    root: &Path,
    me: &str,
    staged: &[(FileDiff, Choice)],
    deadline: Instant,
) -> Result<Vec<Revert>, crate::Error> {
    let found = in_plan(state_dir, root, me, staged, deadline)?;
    if found.is_empty() || told(state_dir, me, &found) {
        return Ok(Vec::new());
    }
    Ok(found)
}

fn in_plan(
    state_dir: &Path,
    root: &Path,
    me: &str,
    staged: &[(FileDiff, Choice)],
    deadline: Instant,
) -> Result<Vec<Revert>, crate::Error> {
    // No registered workspace: no session is live here.
    let Some(live) = super::commit::live_at(state_dir, root, deadline)? else {
        return Ok(Vec::new());
    };
    let paths: Vec<String> = staged.iter().map(|(file, _)| file.path.clone()).collect();
    let entries = crate::journal::entries_for(state_dir, root, &paths);
    let peers = PeerLines::read(me, root, &paths, &entries, &live, deadline)?;
    Ok(staged
        .iter()
        .flat_map(|(file, choice)| {
            let hunks: Vec<&Hunk> = match choice {
                Choice::Whole => file.hunks.iter().collect(),
                Choice::Hunks(own) => own.iter().filter_map(|i| file.hunks.get(*i)).collect(),
            };
            reverted(&file.path, hunks, &peers)
        })
        .collect())
}

/// Whether `me` was told of `reverts` already; if not, it is now.
fn told(state_dir: &Path, me: &str, reverts: &[Revert]) -> bool {
    let fields: Vec<String> = reverts
        .iter()
        .map(|r| format!("{}\0{}\0{}", r.path, r.lines, r.session_id))
        .collect();
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    crate::journal::told(
        state_dir,
        me,
        &crate::ids::wire_id("commit-revert-held", &fields),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::line_key;

    const ALICE: &str = "claude-code.alice";
    const BOB: &str = "claude-code.bob";

    /// Alice added `lines` to `path`.
    fn alices(path: &str, lines: &[&str]) -> PeerLines {
        let mut peers = PeerLines::default();
        for line in lines {
            peers.add(path, &line_key(line.as_bytes()), ALICE);
        }
        peers
    }

    fn hunks(diff: &str) -> Vec<FileDiff> {
        super::super::commit_diff::parse_diff(diff.as_bytes()).unwrap()
    }

    const DELETION: &str = "diff --git a/adr.md b/adr.md\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/adr.md\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-# ADR 0055\n-}\n-Windows needs a named pipe.\n";

    #[test]
    fn a_deleted_file_reverts_the_peer_that_added_its_lines() {
        let files = hunks(DELETION);
        let peers = alices("adr.md", &["# ADR 0055\n"]);
        let found = reverted("adr.md", &files[0].hunks, &peers);
        assert_eq!(
            found,
            vec![Revert {
                path: "adr.md".into(),
                lines: "lines 1-3".into(),
                session_id: ALICE.into(),
            }]
        );
        assert!(found[0].line().contains(ALICE));
    }

    #[test]
    fn a_removed_brace_or_a_line_of_another_path_or_session_is_no_revert() {
        let files = hunks(DELETION);
        // Only the brace is Alice's: too little text to tell.
        assert!(reverted("adr.md", &files[0].hunks, &alices("adr.md", &["}\n"])).is_empty());
        // Her line, but in another file.
        let elsewhere = alices("other.md", &["# ADR 0055\n"]);
        assert!(reverted("adr.md", &files[0].hunks, &elsewhere).is_empty());
        // A line nobody live added.
        assert!(reverted("adr.md", &files[0].hunks, &PeerLines::default()).is_empty());
    }

    #[test]
    fn an_added_line_matching_a_peers_is_no_revert_and_each_peer_is_named_once_per_hunk() {
        let added = "diff --git a/a.md b/a.md\nindex 1111111..2222222 100644\n--- a/a.md\n+++ b/a.md\n@@ -2,2 +2,1 @@\n-first of Alice's\n-second of Alice's\n+# ADR 0055\n";
        let files = hunks(added);
        let mut peers = alices("a.md", &["# ADR 0055\n"]);
        assert!(reverted("a.md", &files[0].hunks, &peers).is_empty());
        for line in ["first of Alice's\n", "second of Alice's\n"] {
            peers.add("a.md", &line_key(line.as_bytes()), ALICE);
            peers.add("a.md", &line_key(line.as_bytes()), BOB);
        }
        let found = reverted("a.md", &files[0].hunks, &peers);
        let named: Vec<&str> = found.iter().map(|r| r.session_id.as_str()).collect();
        assert_eq!(named, vec![ALICE, BOB]);
        // Where the hunk is in the file as it would be committed.
        assert!(found.iter().all(|r| r.lines == "line 2"), "{found:?}");
    }
}
