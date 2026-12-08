//! A commit that removes lines a live peer added recently (issue #737).
//!
//! `commit --mine` holds such a commit once per peer; repeated, it goes
//! through. Short lines (braces, blanks) are ignored.

use super::attribution::{is_live, lines_of};
use super::commit::diff;
use super::commit_diff::{FileDiff, Hunk, body_lines};
use super::commit_mine::{Choice, git_bounded};
use crate::ids::is_own;
use crate::ownership::journal::Entry;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// Moves of `HEAD` read for commits peers made.
const MAX_MOVES: usize = 64;
/// Minimum trimmed byte length for a removed line to count as a revert.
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
struct PeerLines(BTreeMap<String, BTreeMap<String, BTreeSet<String>>>);

impl PeerLines {
    fn add(&mut self, path: &str, key: &str, session: &str) {
        self.0
            .entry(path.to_owned())
            .or_default()
            .entry(key.to_owned())
            .or_default()
            .insert(session.to_owned());
    }

    /// Lines of `paths` added by live peers in journal entries or recent `commit --mine`
    /// commits, excluding lines `me` also added.
    fn read(
        me: &str,
        root: &Path,
        paths: &[String],
        entries: &[Entry],
        live: &BTreeSet<String>,
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
        let peer = |session: &str| !is_own(me, session) && is_live(live, session);
        let mut lines = Self::default();
        for entry in entries
            .iter()
            .filter(|e| paths.iter().any(|p| p == &e.path) && peer(&e.session_id))
        {
            for key in entry.lines.iter().flat_map(|l| &l.added) {
                lines.add(&entry.path, key, &entry.session_id);
            }
        }
        let limit = format!("-n{MAX_MOVES}");
        let listed = git_bounded(
            root,
            &[
                "log",
                "--walk-reflogs",
                "--format=%H %gs",
                &limit,
                "HEAD",
                "--",
            ],
            None,
            deadline,
            1024 * 1024,
        )?;
        let mut seen = BTreeSet::new();
        let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
        for line in String::from_utf8_lossy(&listed).lines() {
            let Some((commit, session)) = line.split_once(' ').and_then(|(commit, msg)| {
                Some((commit, super::commit_mine::mine_session_from_reflog(msg)?))
            }) else {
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

    /// Strict unattended revert scan (ADR 0062): includes all other sessions'
    /// uncommitted journal entries (live or stale/ended, including adopted
    /// entries under their original writer) and recent `commit --mine` reflog
    /// commits of live peers, using safe Git flags.
    fn read_strict(
        me: &str,
        root: &Path,
        paths: &[String],
        entries: &[Entry],
        live: &BTreeSet<String>,
        prefix: &[String],
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
        let mut lines = Self::default();
        for entry in entries
            .iter()
            .filter(|e| paths.iter().any(|p| p == &e.path))
        {
            let writer = entry.adopted_from.as_deref().unwrap_or(&entry.session_id);
            if !is_own(me, writer) {
                for key in entry.lines.iter().flat_map(|l| &l.added) {
                    lines.add(&entry.path, key, writer);
                }
            }
        }
        let live_peer = |session: &str| !is_own(me, session) && is_live(live, session);
        let limit = format!("-n{MAX_MOVES}");
        let listed = super::commit_mine::git_safe(
            root,
            prefix,
            &[
                "log",
                "--walk-reflogs",
                "--format=%H %gs",
                &limit,
                "HEAD",
                "--",
            ],
            None,
            deadline,
            1024 * 1024,
        )?;
        let mut seen = BTreeSet::new();
        let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
        for line in String::from_utf8_lossy(&listed).lines() {
            let Some((commit, session)) = line.split_once(' ').and_then(|(commit, msg)| {
                Some((commit, super::commit_mine::mine_session_from_reflog(msg)?))
            }) else {
                continue;
            };
            if !live_peer(session) || !seen.insert(commit.to_owned()) {
                continue;
            }
            let Ok(files) = super::commit::diff_safe(
                root,
                prefix,
                &[&format!("{commit}^"), commit],
                &literal,
                deadline,
            ) else {
                continue;
            };
            for file in files {
                for key in file.hunks.iter().flat_map(|h| &h.added) {
                    lines.add(&file.path, key, session);
                }
            }
        }
        for entry in entries
            .iter()
            .filter(|e| e.adopted_from.is_none() && is_own(me, &e.session_id))
        {
            if let Some(keys) = lines.0.get_mut(&entry.path) {
                for key in entry.lines.iter().flat_map(|l| &l.added) {
                    keys.remove(key);
                }
            }
        }
        Ok(lines)
    }
}

/// Hunks of `path` that remove a non-trivial line added by a peer: one `Revert` per hunk and peer.
fn reverted<'a>(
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
        let mut sessions = BTreeSet::new();
        for (key, line) in hunk.removed.iter().zip(body_lines(&hunk.body)) {
            let text = line
                .get(1..)
                .unwrap_or_default()
                .split(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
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

/// Live-peer lines that `staged` would remove, if `me` was not already held for them.
pub(super) fn held(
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
    let entries = crate::ownership::journal::entries_for(state_dir, root, &paths);
    let peers = PeerLines::read(me, root, &paths, &entries, &live, deadline)?;
    let found: Vec<Revert> = staged
        .iter()
        .flat_map(|(file, choice)| {
            let hunks: Vec<&Hunk> = match choice {
                Choice::Whole => file.hunks.iter().collect(),
                Choice::Hunks(own) => own.iter().filter_map(|i| file.hunks.get(*i)).collect(),
            };
            reverted(&file.path, hunks, &peers)
        })
        .collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let fields: Vec<String> = found
        .iter()
        .map(|r| format!("{}\0{}\0{}", r.path, r.lines, r.session_id))
        .collect();
    let refs: Vec<&str> = fields.iter().map(String::as_str).collect();
    if crate::ownership::journal::told(
        state_dir,
        me,
        &crate::ids::wire_id("commit-revert-held", &refs),
    ) {
        return Ok(Vec::new());
    }
    Ok(found)
}

/// Strict unattended hold check (ADR 0062): detects peer lines that `staged`
/// would remove without ever recording or honoring a `journal::told` retry
/// override. Fails closed if the coordinator cannot report live sessions.
pub(crate) fn detect_strict(
    state_dir: &Path,
    root: &Path,
    workspace_id: &str,
    me: &str,
    staged: &[(FileDiff, Choice)],
    prefix: &[String],
    deadline: Instant,
) -> Result<Vec<Revert>, crate::Error> {
    let live = super::liveness::live_in(state_dir, workspace_id, deadline)?;
    detect_strict_with_live(state_dir, root, me, staged, &live, prefix, deadline)
}

/// Inner strict hold check taking an already-resolved live session set.
pub(crate) fn detect_strict_with_live(
    state_dir: &Path,
    root: &Path,
    me: &str,
    staged: &[(FileDiff, Choice)],
    live: &BTreeSet<String>,
    prefix: &[String],
    deadline: Instant,
) -> Result<Vec<Revert>, crate::Error> {
    let paths: Vec<String> = staged.iter().map(|(file, _)| file.path.clone()).collect();
    let entries = crate::ownership::journal::entries_for(state_dir, root, &paths);
    let peers = PeerLines::read_strict(me, root, &paths, &entries, live, prefix, deadline)?;
    let found: Vec<Revert> = staged
        .iter()
        .flat_map(|(file, choice)| {
            let hunks: Vec<&Hunk> = match choice {
                Choice::Whole => file.hunks.iter().collect(),
                Choice::Hunks(own) => own.iter().filter_map(|i| file.hunks.get(*i)).collect(),
            };
            reverted(&file.path, hunks, &peers)
        })
        .collect();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::line_keys::line_key;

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
