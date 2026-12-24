//! `langspan catch-up` (issue #728): bring a shared checkout's branch up to
//! date with its integration branch without disturbing the edits sessions
//! have in progress there. A whole-tree merge refuses whenever any session
//! edits a file the integration branch changed, and a reset would drop the
//! edit, so this goes file by file instead:
//!
//! 1. the merge of the branch and the fetched integration branch is made in
//!    the object database (`git merge-tree`); a conflict between their
//!    commits moves nothing;
//! 2. each file the merge changes is planned: a file nobody edited takes
//!    the new version; an edited one gets the incoming change merged into
//!    its working copy (`git merge-file`); anything else (a conflict, a
//!    deletion against an edit, a staged change, a symbolic link) leaves the
//!    whole round undone, so the checkout never holds half of a merge;
//! 3. the files are written, the branch moves by compare-and-swap, and the
//!    index takes the new versions of exactly those paths.
//!
//! Only the files the merge changes are read or written. Writing comes
//! before the branch moves: when a commit moves the branch meanwhile, the
//! next round finds the files already holding the new versions and merges
//! nothing twice. The sessions whose edits were merged into, or whose edits
//! hold the round back, are told through the coordinator (`tell`).
//!
//! In a checkout many sessions share, nobody may merge, so a conflict
//! between the branch's own commits and the incoming ones would wait for
//! ever (issue #877). [`Prefer::upstream`], off by default, settles it with
//! the integration branch's side. A conflict with an uncommitted edit always
//! waits: keeping either side's whole hunk would undo the other's lines in
//! the working tree while the branch holds them, which leaves a tree that
//! no longer builds (the orchestrator's sync-trunk.sh did that with
//! `git merge-file --ours`).

use super::{Merge, is_ancestor, merge_tree, oid, remote_tip, revision, text, tree_of};
use crate::{fs::file_state, git};
use langspan_core::FileState;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

/// What one catch-up may take, the fetch included, unless `--timeout-s`
/// says otherwise. A shared checkout of a large repository on a busy disk
/// took 77 s to fetch and 71 s to merge in memory (30 November 2026), so 120
/// s refused every round there; catch-up runs from a loop, not a hook, and
/// nothing waits on it.
pub const DEFAULT_TIMEOUT_S: u64 = 600;
/// The most `--timeout-s` may give.
pub const MAX_TIMEOUT_S: u64 = 3600;
/// The largest file version read from Git or merged.
const MAX_FILE: usize = 16 * 1024 * 1024;
/// The most paths one Git listing may name.
const MAX_LISTING: usize = 4 * 1024 * 1024;
/// Why a file is left alone after others may already have been written.
const EDITED: &str = "it was edited while catch-up ran and is left as it is; the branch was not moved, and files written before it hold the new versions. Run catch-up again";

/// What `catch_up` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum CaughtUp {
    /// `branch` already contains `upstream`; nothing changed.
    UpToDate { branch: String, upstream: String },
    /// `branch` is now `commit`, which contains `upstream`. `taken` files had
    /// no edit and hold the new version; `merged` ones had the incoming
    /// change merged into their uncommitted edit.
    Moved {
        branch: String,
        upstream: String,
        commit: String,
        taken: Vec<String>,
        merged: Vec<String>,
    },
    /// Nothing was written or moved, because of each of `left`.
    Waiting {
        branch: String,
        upstream: String,
        commit: String,
        left: Vec<Left>,
    },
    /// The branch or a file changed while this ran, and the branch was not
    /// moved. When `written`, the files already hold the new versions (a
    /// commit moved the branch after they were written). Run it again.
    Raced {
        branch: String,
        upstream: String,
        written: bool,
    },
}

impl CaughtUp {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::UpToDate { .. } | Self::Moved { .. } => 0,
            Self::Waiting { .. } | Self::Raced { .. } => 1,
        }
    }
}

/// What catch-up settles instead of waiting. Off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Prefer {
    /// `--upstream-wins`: where the branch's own commits conflict with the
    /// incoming ones, in content or as a change against a deletion, the
    /// incoming side wins. For a branch whose commits reach the integration
    /// branch through `land`, which carries the version that landed.
    pub upstream: bool,
}

/// A file that holds a round back, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Left {
    pub path: String,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The branch's own commits conflict with the incoming ones.
    CommitsConflict,
    /// The incoming change conflicts with an uncommitted edit.
    EditConflicts,
    /// Edited here, deleted by the incoming change.
    DeletedUpstream,
    /// Deleted here, changed by the incoming change.
    DeletedHere,
    /// Untracked here, added with other content by the incoming change.
    UntrackedDiffers,
    /// The index holds a version that is neither the old nor the new one.
    Staged,
    /// A symbolic link, submodule or directory, or under a symbolic link.
    NotARegularFile,
}

impl Why {
    /// What a person reads after the path.
    pub fn says(self) -> &'static str {
        match self {
            Self::CommitsConflict => "this branch's commits conflict with the incoming ones",
            Self::EditConflicts => "the incoming change conflicts with an uncommitted edit",
            Self::DeletedUpstream => {
                "the incoming change deletes it, and it has an uncommitted edit"
            }
            Self::DeletedHere => "it is deleted here, and the incoming change changes it",
            Self::UntrackedDiffers => {
                "it is untracked here, and the incoming change adds other content"
            }
            Self::Staged => "it has a staged change; unstage it or commit it",
            Self::NotARegularFile => "it is not a regular file here or in Git; update it by hand",
        }
    }
}

/// A Git tree entry: mode and object ID.
type Entry = (String, String);

/// One path the merge changes.
struct Change {
    path: String,
    old: Option<Entry>,
    new: Option<Entry>,
}

enum Action {
    /// The file already holds the new version (or is already gone).
    Keep,
    /// No edit: write the new version, or remove the file.
    Take,
    /// The incoming change merged into the edit.
    Merge(Vec<u8>),
    Left(Why),
}

/// Merge `remote`'s `onto` (the current branch's name when absent) into the
/// branch checked out at `root`, file by file. See the module comment.
pub fn catch_up(
    root: &Path,
    remote: &str,
    onto: Option<&str>,
    prefer: Prefer,
    timeout: Duration,
) -> Result<CaughtUp, crate::Error> {
    let deadline = Instant::now() + timeout;
    let top = text(root, &["rev-parse", "--show-toplevel"], deadline).map_err(|_| {
        format!(
            "{} is not in a Git checkout; run catch-up in the checkout to bring up to date, or name it with --root. Nothing was changed",
            root.display()
        )
    })?;
    let root = fs::canonicalize(top)?;
    let root = root.as_path();
    let branch = text(root, &["symbolic-ref", "-q", "HEAD"], deadline).map_err(
        |_| "HEAD is detached; catch-up moves the branch the checkout is on. Nothing was changed",
    )?;
    let name = branch
        .strip_prefix("refs/heads/")
        .unwrap_or(&branch)
        .to_owned();
    let onto = revision(onto.unwrap_or(&name))?;
    let upstream = format!("{remote}/{onto}");
    let theirs = remote_tip(root, remote, onto, deadline)?;
    let head = oid(text(root, &["rev-parse", "--verify", "HEAD"], deadline)?)?;
    if is_ancestor(root, &theirs, &head, deadline)? {
        return Ok(CaughtUp::UpToDate {
            branch: name,
            upstream,
        });
    }
    let waiting = |left| {
        Ok(CaughtUp::Waiting {
            branch: name.clone(),
            upstream: upstream.clone(),
            commit: theirs.clone(),
            left,
        })
    };
    let fast_forward = is_ancestor(root, &head, &theirs, deadline)?;
    let tree = if fast_forward {
        tree_of(root, &theirs, deadline)?
    } else {
        let merged = if prefer.upstream {
            super::upstream_wins(root, &head, &theirs, deadline)?
        } else {
            merge_tree(root, &head, &theirs, None, deadline)?
        };
        match merged {
            Merge::Clean(tree) => tree,
            Merge::Conflict { paths, .. } => {
                return waiting(
                    paths
                        .into_iter()
                        .map(|path| Left {
                            path,
                            why: Why::CommitsConflict,
                        })
                        .collect(),
                );
            }
        }
    };
    let changes = changes(root, &head, &tree, deadline)?;
    let current = hashes(root, &changes, deadline)?;
    let index = index_entries(root, &changes, deadline)?;
    let plan: Vec<Action> = changes
        .iter()
        .map(|change| resolve(root, change, &current, &index, deadline))
        .collect::<Result<_, _>>()?;
    let left: Vec<Left> = changes
        .iter()
        .zip(&plan)
        .filter_map(|(change, action)| match action {
            Action::Left(why) => Some(Left {
                path: change.path.clone(),
                why: *why,
            }),
            _ => None,
        })
        .collect();
    if !left.is_empty() {
        return waiting(left);
    }
    let commit = if fast_forward {
        theirs
    } else {
        let message = format!("Merge {upstream} into {name}");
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
        let made = git::output(root, &args, deadline, 128).map_err(|e| {
            format!(
                "{e}; a merge commit needs your Git user.name and user.email. Nothing was changed"
            )
        })?;
        oid(String::from_utf8_lossy(&made).trim().to_owned())?
    };
    let raced = |written| CaughtUp::Raced {
        branch: name.clone(),
        upstream: upstream.clone(),
        written,
    };
    let seen: Vec<_> = changes.iter().map(|c| version(root, &c.path)).collect();
    if text(root, &["rev-parse", "--verify", "HEAD"], deadline)? != head
        || hashes(root, &changes, deadline)? != current
    {
        return Ok(raced(false));
    }
    let (taken, merged) = write_all(root, &changes, plan, &seen, deadline)?;
    let args = [
        "update-ref",
        "-m",
        "langspan catch-up",
        &branch,
        &commit,
        &head,
    ];
    if !git::run_with_env(root, &args, &[], deadline, 256)?
        .0
        .success()
    {
        return Ok(raced(true));
    }
    update_index(root, &changes, deadline)?;
    Ok(CaughtUp::Moved {
        branch: name,
        upstream,
        commit,
        taken,
        merged,
    })
}

/// The regular file at `path`, or that there is none; `None` for the rest.
fn version(root: &Path, path: &str) -> Option<FileState> {
    file_state::read_within(root, path, u64::MAX - 1).map(|b| file_state::version_of(b.as_deref()))
}

/// Carry out `plan`: the paths taken and the paths merged into an edit. A
/// file that is not as `seen` right before it is replaced is left alone, and
/// stops the round; only an edit saved between that look and the rename is
/// lost.
fn write_all(
    root: &Path,
    changes: &[Change],
    plan: Vec<Action>,
    seen: &[Option<FileState>],
    deadline: Instant,
) -> Result<(Vec<String>, Vec<String>), crate::Error> {
    let (mut taken, mut merged) = (Vec::new(), Vec::new());
    for ((change, action), seen) in changes.iter().zip(plan).zip(seen) {
        let unedited = || match version(root, &change.path) {
            now if now.is_some() && now == *seen => Ok(()),
            _ => Err(io::Error::other(EDITED)),
        };
        match action {
            Action::Keep => taken.push(change.path.clone()),
            Action::Take => {
                match &change.new {
                    Some((_, id)) => {
                        let bytes =
                            git::output(root, &["cat-file", "blob", id], deadline, MAX_FILE)?;
                        write(root, change, &bytes, unedited)?;
                    }
                    None => {
                        let full = root.join(&change.path);
                        unedited()
                            .and_then(|()| fs::remove_file(&full))
                            .map_err(|e| format!("cannot remove {}: {e}", change.path))?;
                        let mut dir = full.parent();
                        while let Some(at) =
                            dir.filter(|at| *at != root && fs::remove_dir(at).is_ok())
                        {
                            dir = at.parent();
                        }
                    }
                }
                taken.push(change.path.clone());
            }
            Action::Merge(bytes) => {
                write(root, change, &bytes, unedited)?;
                merged.push(change.path.clone());
            }
            Action::Left(_) => {}
        }
    }
    Ok((taken, merged))
}

/// The paths that differ between the trees, each with both entries.
fn changes(
    root: &Path,
    from: &str,
    to: &str,
    deadline: Instant,
) -> Result<Vec<Change>, crate::Error> {
    let args = ["diff-tree", "-r", "-z", "--no-renames", from, to];
    let raw = String::from_utf8(git::output(root, &args, deadline, MAX_LISTING)?)
        .map_err(|_| "Git named a path that is not UTF-8; nothing was changed")?;
    let mut fields = raw.split('\0').filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let mut w = meta.trim_start_matches(':').split(' ');
        let (Some(old_mode), Some(new_mode), Some(old_oid), Some(new_oid), Some(_), None) =
            (w.next(), w.next(), w.next(), w.next(), w.next(), w.next())
        else {
            return Err("Git listed a change catch-up cannot read; nothing was changed".into());
        };
        if path.is_empty()
            || path.starts_with('/')
            || path
                .split('/')
                .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
        {
            return Err(format!(
                "Git named the path {path:?}, which catch-up does not write; nothing was changed"
            )
            .into());
        }
        let entry =
            |mode: &str, id: &str| (mode != "000000").then(|| (mode.to_owned(), id.to_owned()));
        changes.push(Change {
            path: path.to_owned(),
            old: entry(old_mode, old_oid),
            new: entry(new_mode, new_oid),
        });
    }
    Ok(changes)
}

/// What is on disk at `path`: `None` when nothing is, `Some(false)` when it
/// is not a regular file or lies under a symbolic link.
fn on_disk(root: &Path, path: &str) -> Option<bool> {
    let mut at = root.to_path_buf();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let meta = fs::symlink_metadata(&at).ok()?;
        let ok = if parts.peek().is_none() {
            meta.is_file()
        } else {
            meta.is_dir()
        };
        if !ok {
            return Some(false);
        }
    }
    Some(true)
}

/// The object ID of each changed path's working file, written to the object
/// database so it can be merged; absent when there is none.
fn hashes(
    root: &Path,
    changes: &[Change],
    deadline: Instant,
) -> Result<BTreeMap<String, Option<String>>, crate::Error> {
    let mut found = BTreeMap::new();
    let mut files = Vec::new();
    for change in changes {
        match on_disk(root, &change.path) {
            Some(true) => files.push(change.path.as_str()),
            Some(false) => {
                found.insert(change.path.clone(), Some(String::new()));
            }
            None => {
                found.insert(change.path.clone(), None);
            }
        }
    }
    for chunk in files.chunks(500) {
        let mut args = vec!["hash-object", "-w", "--"];
        args.extend(chunk);
        let ids = String::from_utf8(git::output(root, &args, deadline, 128 * chunk.len())?)
            .map_err(|_| "Git output is not UTF-8")?;
        for (path, id) in chunk.iter().zip(ids.lines()) {
            found.insert((*path).to_owned(), Some(oid(id.to_owned())?));
        }
    }
    Ok(found)
}

/// The index entry of each changed path, at stage 0; `None` when absent.
/// An unmerged path has an entry no version matches.
fn index_entries(
    root: &Path,
    changes: &[Change],
    deadline: Instant,
) -> Result<BTreeMap<String, Entry>, crate::Error> {
    let literal = [("GIT_LITERAL_PATHSPECS", OsStr::new("1"))];
    let mut entries = BTreeMap::new();
    for chunk in changes.chunks(500) {
        let mut args = vec!["ls-files", "-s", "-z", "--"];
        args.extend(chunk.iter().map(|change| change.path.as_str()));
        let (status, raw) = git::run_with_env(root, &args, &literal, deadline, MAX_LISTING)?;
        if !status.success() {
            return Err("Git could not read the index; nothing was changed".into());
        }
        let raw = String::from_utf8(raw).map_err(|_| "Git output is not UTF-8")?;
        for record in raw.split('\0').filter(|record| !record.is_empty()) {
            let Some((meta, path)) = record.split_once('\t') else {
                continue;
            };
            let mut w = meta.split(' ');
            if let (Some(mode), Some(id), Some(stage), None) =
                (w.next(), w.next(), w.next(), w.next())
            {
                let id = if stage == "0" { id } else { "unmerged" };
                entries.insert(path.to_owned(), (mode.to_owned(), id.to_owned()));
            }
        }
    }
    Ok(entries)
}

/// What to do with one changed path.
fn resolve(
    root: &Path,
    change: &Change,
    current: &BTreeMap<String, Option<String>>,
    index: &BTreeMap<String, Entry>,
    deadline: Instant,
) -> Result<Action, crate::Error> {
    let regular = |entry: &Option<Entry>| {
        entry
            .as_ref()
            .is_none_or(|(mode, _)| mode == "100644" || mode == "100755")
    };
    let current = current.get(&change.path).and_then(Option::as_deref);
    if !regular(&change.old) || !regular(&change.new) || current == Some("") {
        return Ok(Action::Left(Why::NotARegularFile));
    }
    fn id(entry: &Option<Entry>) -> Option<&str> {
        entry.as_ref().map(|(_, id)| id.as_str())
    }
    if current == id(&change.new) {
        return Ok(Action::Keep);
    }
    let staged = index.get(&change.path);
    if staged != change.old.as_ref() && staged != change.new.as_ref() {
        return Ok(Action::Left(Why::Staged));
    }
    if current == id(&change.old) {
        return Ok(Action::Take);
    }
    Ok(match (&change.old, &change.new, current) {
        (None, _, _) => Action::Left(Why::UntrackedDiffers),
        (Some(_), None, _) => Action::Left(Why::DeletedUpstream),
        (Some(_), Some(_), None) => Action::Left(Why::DeletedHere),
        (Some((_, base)), Some((_, theirs)), Some(ours)) => {
            let args = ["merge-file", "-p", "--object-id", ours, base, theirs];
            let (status, merged) = git::run_with_env(root, &args, &[], deadline, MAX_FILE)?;
            if status.success() {
                Action::Merge(merged)
            } else {
                Action::Left(Why::EditConflicts)
            }
        }
    })
}

/// Replace the changed file with `bytes` in one rename if it is `unedited`,
/// keeping its permissions and setting the executable bits as Git's mode says.
fn write(
    root: &Path,
    change: &Change,
    bytes: &[u8],
    unedited: impl Fn() -> io::Result<()>,
) -> Result<(), crate::Error> {
    let path = &change.path;
    let full = root.join(path);
    let failed = |e: io::Error| format!("cannot write {path}: {e}");
    let dir = full
        .parent()
        .ok_or_else(|| format!("cannot write {path}: it has no directory"))?;
    fs::create_dir_all(dir).map_err(failed)?;
    let permissions = permissions(&full, change.new.as_ref());
    let name = full
        .file_name()
        .map(OsStr::to_string_lossy)
        .unwrap_or_default();
    let temporary = dir.join(format!(".{name}.langspan-catch-up-{}", std::process::id()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        unedited()?;
        fs::rename(&temporary, &full)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|e| failed(e).into())
}

/// `full`'s mode, 0644 when it is missing, with the executable bits set as
/// `entry`'s mode says.
#[cfg(unix)]
fn permissions(full: &Path, entry: Option<&Entry>) -> Option<fs::Permissions> {
    use std::os::unix::fs::PermissionsExt;
    let mut mode = fs::metadata(full)
        .map(|meta| meta.permissions().mode() & 0o777)
        .unwrap_or(0o644);
    if entry.is_some_and(|(mode, _)| mode == "100755") {
        mode |= (mode & 0o444) >> 2;
    } else {
        mode &= !0o111;
    }
    Some(fs::Permissions::from_mode(mode))
}

/// Windows files have no executable bits, so the new file keeps the
/// directory's defaults.
#[cfg(windows)]
fn permissions(_full: &Path, _entry: Option<&Entry>) -> Option<fs::Permissions> {
    None
}

/// Point the index at the new version of every changed path. Retried for
/// two seconds while another Git command holds the index lock.
fn update_index(root: &Path, changes: &[Change], deadline: Instant) -> Result<(), crate::Error> {
    let mut added = vec!["update-index", "--add"];
    let mut removed = vec!["update-index", "--force-remove", "--"];
    for change in changes {
        match &change.new {
            Some((mode, id)) => added.extend(["--cacheinfo", mode, id, &change.path]),
            None => removed.push(&change.path),
        }
    }
    let mut steps = vec![added, removed];
    steps.retain(|args| args.len() > 3);
    for _ in 0..20 {
        while let Some(args) = steps.first() {
            if !git::run_with_env(root, args, &[], deadline, 4096)?
                .0
                .success()
            {
                break;
            }
            steps.remove(0);
        }
        if steps.is_empty() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).take(20).collect();
    Err(format!(
        "the branch moved and the files were written, but Git could not update the index; run `git reset -q -- {}` to point it at the new versions",
        paths.join(" ")
    )
    .into())
}

/// The most paths one message names.
const TOLD_PATHS: usize = 10;

/// Tell each session that wrote a file `caught` merged into, or whose edit
/// holds the round back, what happened to it, as a message from the owner
/// through the coordinator. Returns the sessions told; a session the
/// coordinator refused is named in the error, after the others were told.
pub fn tell(state_dir: &Path, root: &Path, caught: &CaughtUp) -> Result<Vec<String>, crate::Error> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let (branch, upstream, commit, paths, moved) = match caught {
        CaughtUp::Moved {
            branch,
            upstream,
            commit,
            merged,
            ..
        } => (branch, upstream, commit, merged.clone(), true),
        CaughtUp::Waiting {
            branch,
            upstream,
            commit,
            left,
        } => (
            branch,
            upstream,
            commit,
            left.iter()
                .filter(|l| !matches!(l.why, Why::CommitsConflict | Why::NotARegularFile))
                .map(|l| l.path.clone())
                .collect(),
            false,
        ),
        _ => return Ok(Vec::new()),
    };
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let root = fs::canonicalize(text(root, &["rev-parse", "--show-toplevel"], deadline)?)?;
    let entries = crate::ownership::journal::entries_for(state_dir, &root, &paths);
    let writers = crate::ownership::journal::writers(&entries);
    if writers.is_empty() {
        return Ok(Vec::new());
    }
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"]).map_err(|e| {
        format!("could not tell the sessions editing these files: coordinator: {e}")
    })?;
    let workspace_id = state
        .workspaces()
        .values()
        .find(|w| fs::canonicalize(&w.root).ok().as_deref() == Some(root.as_path()))
        .map(|w| w.workspace_id.clone())
        .ok_or_else(|| {
            format!(
                "could not tell the sessions editing these files: {} is not a registered workspace",
                root.display()
            )
        })?;
    let (mut told, mut refused) = (Vec::new(), Vec::new());
    for (session, paths) in writers {
        let paths: Vec<String> = paths
            .into_iter()
            .take(TOLD_PATHS)
            .map(str::to_owned)
            .collect();
        let names = paths.join(", ");
        let text = if moved {
            format!(
                "langspan catch-up merged {upstream}'s change to {names} into your uncommitted edit and moved {branch} to {commit}. Re-read those files before you edit them again."
            )
        } else {
            format!(
                "langspan catch-up could not bring {branch} up to date with {upstream}: {upstream}'s change to {names} conflicts with your uncommitted edit, so nothing was changed. See it with `git diff HEAD {commit} -- <file>` and make your edit fit it; the checkout stays behind until then."
            )
        };
        let id = crate::ids::wire_id("catch-up-told", &[&text, session]);
        let request = crate::protocol::Request::new(
            id,
            langspan_core::Command::SendMessage {
                workspace_id: workspace_id.clone(),
                from: None,
                to: Some(session.to_owned()),
                text,
                paths,
                to_paths: Vec::new(),
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
        );
        match crate::ipc::client::call_until(state_dir, &request, deadline).map(|r| r.outcome) {
            Ok(langspan_core::Outcome::MessageSent { .. }) => told.push(session.to_owned()),
            Ok(langspan_core::Outcome::Error { message, .. }) => {
                refused.push(format!("{session} ({message})"));
            }
            Ok(_) => refused.push(format!("{session} (an unexpected answer)")),
            Err(e) => refused.push(format!("{session} ({e})")),
        }
    }
    if refused.is_empty() {
        Ok(told)
    } else {
        Err(format!("could not tell {}; told {}", refused.join(", "), told.len()).into())
    }
}
