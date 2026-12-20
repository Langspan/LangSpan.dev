//! Checks bound to exact trees, combining branches without a working tree,
//! and landing a result that has current evidence. Every Git write here is
//! an object, a ref under `refs/langspan/`, or a temporary detached worktree
//! in the system temporary directory. The owner's working tree, index, HEAD
//! and branches are never changed. See ADR 0007.
//!
//! The one exception is `catch_up`, which the owner runs to bring the
//! checkout's own branch, index and files up to date (issue #728).

mod transport;
pub(crate) use transport::{FetchError, push, push_candidate, remote_tip};
pub(crate) mod pick;
pub mod ship;

pub mod catch_up;

use crate::git::oid::Oid;
use crate::{git, process::group::ProcessGroup};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

fn text(root: &Path, args: &[&str], deadline: Instant) -> Result<String, String> {
    let bytes = git::output(root, args, deadline, 64 * 1024)?;
    let text = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
    Ok(text.trim_end_matches('\n').to_owned())
}

fn oid(text: String) -> Result<String, String> {
    Oid::try_from(text)
        .map(String::from)
        .map_err(|_| "Git did not return an object ID".into())
}

/// A branch or commit name supplied by the owner. It is passed to Git as a
/// revision, so it must not be readable as an option.
pub(crate) fn revision(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('-')
        || name.chars().any(|c| c.is_control() || c == ' ')
        || name.contains("..")
        || name.contains(['^', '~', ':', '?', '*', '[', '\\'])
    {
        return Err(format!(
            "{name:?} is not a plain branch or commit name; nothing was done"
        ));
    }
    Ok(name)
}

fn commit(root: &Path, name: &str, deadline: Instant) -> Result<String, String> {
    let revision = format!("{}^{{commit}}", revision(name)?);
    oid(text(
        root,
        &["rev-parse", "--verify", "--quiet", &revision],
        deadline,
    )
    .map_err(|_| format!("{name:?} does not name a commit in this repository"))?)
}

fn tree_of(root: &Path, commit: &str, deadline: Instant) -> Result<String, String> {
    oid(text(
        root,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
        deadline,
    )?)
}

pub(crate) fn is_ancestor(
    root: &Path,
    ancestor: &str,
    of: &str,
    deadline: Instant,
) -> Result<bool, String> {
    let args = ["merge-base", "--is-ancestor", ancestor, of];
    match git::run_with_env(root, &args, &[], deadline, 256)?.0.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("Git could not compare the two commits".into()),
    }
}

/// Distinguishes temporary files and private indexes created at once by one
/// process: the daemon's automatic checks run on several threads.
static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);

fn unique_tag(prefix: &str) -> String {
    let n = SNAPSHOTS.fetch_add(1, Ordering::Relaxed);
    format!("langspan-{prefix}-{}-{n}", std::process::id())
}

struct OwnTempDir(PathBuf);

impl OwnTempDir {
    fn new(prefix: &str) -> Result<Self, crate::Error> {
        use std::hash::{BuildHasher, RandomState};
        let parent = std::env::temp_dir();
        let mut created = Err(std::io::ErrorKind::AlreadyExists.into());
        for _ in 0..16 {
            let salt = RandomState::new().hash_one(()) as u32;
            let path = parent.join(format!("{}-{salt:08x}", unique_tag(prefix)));
            created = crate::fs::local::new_private_directory(&path).map(|()| Self(path));
            if !matches!(&created, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists) {
                break;
            }
        }
        Ok(created.map_err(|e| format!("cannot create a temporary directory: {e}"))?)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for OwnTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The exact tree of the working directory as it is now: every tracked and
/// every untracked, unignored file, as its raw bytes on disk. Built through
/// a private index, so the owner's index is not read into or written.
///
/// No clean or process filter runs: a repository program is not started
/// for a snapshot, and a required filter that is not installed (Git LFS
/// absent) does not stop it. A filtered file that changed locally is
/// therefore recorded as its raw bytes, not as what the filter would store.
/// In a sparse checkout `git add` leaves the paths outside it as they are in
/// HEAD (Git 2.56.0, the tested version), so they are not deletions.
pub fn working_tree(root: &Path, deadline: Instant) -> Result<(Option<String>, String), String> {
    let tag = unique_tag("index");
    let index = PathBuf::from(text(
        root,
        &["rev-parse", "--path-format=absolute", "--git-path", &tag],
        deadline,
    )?);
    let _ = fs::remove_file(&index);
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
    let result = (|| {
        let head = text(root, &["rev-parse", "--revs-only", "HEAD"], deadline)?;
        let head = (!head.is_empty()).then_some(head);
        // Every command on the private index: any of them may rehash a
        // racily clean entry, and that would run a filter.
        let overrides = git::filter_overrides(root, deadline)?;
        let private = |command: &[&str]| {
            let mut arguments: Vec<&str> = overrides.iter().map(String::as_str).collect();
            arguments.extend(["-c", "core.fsmonitor=false"]);
            arguments.extend_from_slice(command);
            git::output_with_env(root, &arguments, &env, deadline, 256)
        };
        if let Some(head) = &head {
            private(&["read-tree", head])?;
        }
        private(&[
            "-c",
            "core.safecrlf=false",
            "-c",
            "advice.addEmbeddedRepo=false",
            "add",
            "-A",
        ])
        .map_err(|e| format!("could not snapshot the working tree: {e}"))?;
        let tree = oid(String::from_utf8_lossy(&private(&["write-tree"])?)
            .trim()
            .to_owned())?;
        Ok((head, tree))
    })();
    let _ = fs::remove_file(&index);
    result
}

/// The most changed paths named in a reason; the rest are counted.
const MAX_CHANGED_SHOWN: usize = 20;
/// The most characters of one named path.
const MAX_CHANGED_PATH: usize = 256;

/// One file that differs between two trees of a checkout. The path is
/// repository text: data, redacted, without control characters and capped.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Changed {
    pub path: String,
    /// `added`, `modified`, `deleted` or `type_changed`.
    pub change: &'static str,
    /// The checkout's index does not track it: a file the command created
    /// that is neither committed nor ignored.
    pub untracked: bool,
}

/// The files that differ from tree `from` to tree `to`, as the checkout at
/// `dir` has them: at most `MAX_CHANGED_SHOWN`, with the total count.
pub(crate) fn changed_files(
    dir: &Path,
    from: &str,
    to: &str,
    deadline: Instant,
) -> Result<(Vec<Changed>, usize), String> {
    let diff = git::output(
        dir,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            from,
            to,
        ],
        deadline,
        1024 * 1024,
    )?;
    let untracked = git::output(
        dir,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        deadline,
        1024 * 1024,
    )?;
    let untracked: std::collections::BTreeSet<&[u8]> = untracked
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .collect();
    let mut fields = diff.split(|byte| *byte == 0).filter(|f| !f.is_empty());
    let (mut shown, mut total) = (Vec::new(), 0);
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        total += 1;
        if shown.len() == MAX_CHANGED_SHOWN {
            continue;
        }
        let change = match status.first() {
            Some(b'A') => "added",
            Some(b'D') => "deleted",
            Some(b'T') => "type_changed",
            _ => "modified",
        };
        let text: String = crate::text::redact::redact(&String::from_utf8_lossy(path))
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_CHANGED_PATH)
            .collect();
        shown.push(Changed {
            path: text,
            change,
            untracked: untracked.contains(path),
        });
    }
    Ok((shown, total))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Merged {
    /// A commit holding the combined result. It may be one of the inputs
    /// when the others were already contained in it.
    pub commit: String,
    pub tree: String,
    /// The target commit first, then each combined branch's commit, as the
    /// owner's branch has it (before any adapting or rebasing).
    pub inputs: Vec<String>,
    /// Files the target renamed after a branch started, which the branch
    /// edits under the old name: its edits are in the new file.
    pub renames: Vec<Rename>,
    /// Identifier renames, adapted and rebased commits: reported beside
    /// `combined` in each result, not inside it.
    #[serde(skip)]
    pub notes: crate::checks::rewrite::Notes,
}

/// How branches are combined (roadmap F5). The default merges each branch
/// unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shape {
    /// Replay each branch's commits onto the result so far instead of
    /// merging it: linear history, with new commits.
    pub rebase: bool,
    /// Add one commit on top of a branch that uses the target's new names
    /// where the branch's added lines still use the old ones, when that is
    /// certain; otherwise stop.
    pub adapt_renames: bool,
}

/// A rename that had already landed, followed while combining `branch`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rename {
    pub branch: String,
    pub from: String,
    pub to: String,
}

/// Paths reported per conflict, at most.
const CONFLICT_PATHS: usize = 64;
/// Files whose conflicting hunks are shown, at most.
const CONFLICT_FILES: usize = 8;
/// Hunks shown per file, at most.
const CONFLICT_HUNKS: usize = 4;
/// Lines shown of each side of a hunk, at most.
const CONFLICT_LINES: usize = 6;
/// Characters shown of one line, at most.
const CONFLICT_LINE_CHARS: usize = 200;
/// A conflicted file larger than this is named, not read.
const CONFLICT_FILE_BYTES: usize = 1024 * 1024;

/// One side of a conflicting hunk, as repository text: data, not
/// instructions. `start` is the hunk's first line in that side's own
/// version of the file (for no lines, the line it would follow plus one),
/// or unset when that version could not be read (the file has another path
/// on that side). `lines` is how many lines it has, `text` the first
/// `CONFLICT_LINES` of them, each at most `CONFLICT_LINE_CHARS` characters,
/// control characters replaced.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Side {
    pub start: Option<u32>,
    pub lines: u32,
    pub text: Vec<String>,
}

/// Where both sides changed the same lines. `target` is the target with
/// the branches named before this one; `branch` is the branch that stopped
/// the combination.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Hunk {
    pub target: Side,
    pub branch: Side,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ConflictFile {
    pub path: String,
    /// Git's conflict types for this path, such as `contents` or
    /// `modify/delete`.
    pub kinds: Vec<String>,
    pub hunks: Vec<Hunk>,
    /// Conflicting hunks in this file that are not shown.
    pub more_hunks: u32,
    /// Why no hunk could be shown, when none could: a binary file, a large
    /// one, or a conflict about the file rather than its lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unshown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Combination {
    Clean(Merged),
    /// Combining stopped at `branch`: these paths conflict, and `files`
    /// shows the hunks of the first `CONFLICT_FILES` of them. With a
    /// rebase, `commit` is the branch commit whose replay conflicted.
    Conflict {
        branch: String,
        commit: Option<String>,
        paths: Vec<String>,
        files: Vec<ConflictFile>,
    },
    /// `--adapt-renames` could not rewrite `branch` with certainty.
    NotAdapted {
        branch: String,
        reason: String,
        notes: crate::checks::rewrite::Notes,
    },
    /// `--rebase` does not replay `branch`.
    NotRebased {
        branch: String,
        reason: String,
        notes: crate::checks::rewrite::Notes,
    },
}

impl Combination {
    /// None when it combined cleanly; else the paths that conflicted, none
    /// when a rewrite stopped it.
    pub(crate) fn conflict_paths(&self) -> Option<&[String]> {
        match self {
            Self::Clean(_) => None,
            Self::Conflict { paths, .. } => Some(paths),
            Self::NotAdapted { .. } | Self::NotRebased { .. } => Some(&[]),
        }
    }
}

/// Git settings every combination uses, whatever the owner's configuration:
/// the result, and so the evidence for it, does not depend on them. Renames
/// are followed, bounded: inexact renames are looked for among at most 1000
/// files on each side (exact renames are always found). Conflicts are
/// marked in the plain two-sided style that `hunks` reads.
const COMBINE_CONFIG: [&str; 8] = [
    "-c",
    "merge.renames=true",
    "-c",
    "merge.conflictStyle=merge",
    "-c",
    "merge.renameLimit=1000",
    "-c",
    "diff.renameLimit=1000",
];

/// Combine `branches` onto `onto` in order, entirely inside the object
/// database. A branch already contained is skipped, a branch that contains
/// the result so far fast-forwards, anything else is a true merge, with
/// renames followed (see `COMBINE_CONFIG`); a merge that changes nothing
/// is kept only under a later change, for its history. With
/// `shape.rebase`, a branch is replayed instead of merged (see `replay`). Identifier renames the target made since a
/// branch started are looked for in every diverged branch (see
/// `rewrite::find`), and with `shape.adapt_renames` its uses are rewritten
/// in one new commit on top of the branch, or the combination stops.
pub(crate) fn combine(
    root: &Path,
    onto: &str,
    branches: &[String],
    shape: Shape,
    deadline: Instant,
) -> Result<Combination, String> {
    if branches.is_empty() || branches.len() > 15 {
        return Err("name between 1 and 15 branches to combine".into());
    }
    let mut current = onto.to_owned();
    let mut inputs = vec![current.clone()];
    let mut renames = Vec::new();
    let mut notes = crate::checks::rewrite::Notes::default();
    let mut kept = (current.clone(), 0);
    for branch in branches {
        let named = commit(root, branch, deadline)?;
        inputs.push(named.clone());
        if is_ancestor(root, &named, &current, deadline)? {
            continue;
        }
        let mut theirs = named;
        let fast_forward = is_ancestor(root, &current, &theirs, deadline)?;
        if !fast_forward {
            match adapt_branch(
                root,
                &current,
                branch,
                theirs,
                shape.adapt_renames,
                &mut notes,
                deadline,
            )
            .map_err(|e| e.to_string())?
            {
                Ok(adapted) => theirs = adapted,
                Err(reason) => {
                    return Ok(Combination::NotAdapted {
                        branch: branch.clone(),
                        reason,
                        notes,
                    });
                }
            }
        }
        if shape.rebase {
            let range = format!("{current}..{theirs}");
            if !text(root, &["rev-list", "--merges", "-n", "1", &range], deadline)?.is_empty() {
                return Ok(Combination::NotRebased {
                    branch: branch.clone(),
                    reason: "it has merge commits, and a rebase landing replays only a linear branch; land it without --rebase, or make it linear first".into(),
                    notes,
                });
            }
        }
        if fast_forward {
            current = theirs;
            kept = (current.clone(), notes.adapted.len());
            continue;
        }
        if shape.rebase {
            renames.extend(renames_followed(root, &current, &theirs, branch, deadline)?);
            match replay(root, &current, branch, &theirs, &mut notes, deadline)? {
                Ok(tip) => {
                    current = tip;
                    kept = (current.clone(), notes.adapted.len());
                }
                Err(stopped) => return Ok(stopped),
            }
            continue;
        }
        match merge_tree(root, &current, &theirs, None, deadline)? {
            Merge::Clean(tree) => {
                let changes = tree != tree_of(root, &current, deadline)?;
                if changes {
                    renames.extend(renames_followed(root, &current, &theirs, branch, deadline)?);
                }
                let message = format!("Merge {branch} (langspan integrate)");
                let args = [
                    "commit-tree",
                    &tree,
                    "-p",
                    &current,
                    "-p",
                    &theirs,
                    "-m",
                    &message,
                ];
                current = oid(text(root, &args, deadline).map_err(|e| {
                    format!("{e}; a merge commit needs your Git user.name and user.email")
                })?)?;
                if changes {
                    kept = (current.clone(), notes.adapted.len());
                }
            }
            Merge::Conflict { paths, files } => {
                return Ok(Combination::Conflict {
                    branch: branch.clone(),
                    commit: None,
                    paths,
                    files,
                });
            }
        }
    }
    let (current, adapted) = kept;
    notes.adapted.truncate(adapted);
    Ok(Combination::Clean(Merged {
        tree: tree_of(root, &current, deadline)?,
        commit: current,
        inputs,
        renames,
        notes,
    }))
}

fn adapt_branch(
    root: &Path,
    current: &str,
    branch: &str,
    mut theirs: String,
    adapt: bool,
    notes: &mut crate::checks::rewrite::Notes,
    deadline: Instant,
) -> Result<Result<String, String>, crate::Error> {
    use crate::checks::rewrite;
    let base = oid(text(root, &["merge-base", current, &theirs], deadline)?)?;
    let mut found = rewrite::find(root, &base, current, branch, &theirs, deadline)?;
    let room = rewrite::MAX_RENAMES - notes.identifier_renames.len();
    let dropped = found.renames.len() > room;
    if dropped {
        found.renames.truncate(room);
        found.incomplete.get_or_insert(format!(
            "more than {} renames on the target are still used; only the first {} are listed",
            rewrite::MAX_RENAMES,
            rewrite::MAX_RENAMES
        ));
    }
    if notes.identifier_renames_incomplete.is_none() {
        notes.identifier_renames_incomplete = found
            .incomplete
            .as_ref()
            .map(|why| format!("{branch}: {why}"));
    }
    let refused = if adapt && (dropped || !found.renames.is_empty()) {
        if let Some(reason) = rewrite::refusal(&found) {
            Some(reason)
        } else {
            match rewrite::adapt(root, &theirs, &found.renames, deadline) {
                Ok(adapted) => {
                    theirs = adapted;
                    notes.adapted.push(rewrite::Adapted {
                        branch: branch.to_owned(),
                        commit: theirs.clone(),
                    });
                    None
                }
                Err(why) => Some(format!("{why}; nothing was pushed")),
            }
        }
    } else {
        None
    };
    notes.identifier_renames.extend(found.renames);
    Ok(refused.map_or(Ok(theirs), Err))
}

pub(crate) enum Merge {
    Clean(String),
    Conflict {
        paths: Vec<String>,
        files: Vec<ConflictFile>,
    },
}

enum TreeMerge {
    Clean(String),
    Conflict(String, Vec<String>, BTreeMap<String, Vec<String>>),
}

fn raw_merge_tree(
    root: &Path,
    extra: &[&str],
    sides: [&str; 2],
    max_bytes: usize,
    deadline: Instant,
) -> Result<Option<TreeMerge>, crate::Error> {
    let mut args = COMBINE_CONFIG.to_vec();
    args.extend(["merge-tree", "--write-tree", "--name-only", "-z"]);
    args.extend_from_slice(extra);
    args.extend(sides);
    let (status, output) = git::run_with_env(root, &args, &[], deadline, max_bytes)?;
    let output = String::from_utf8(output).map_err(|_| "Git output is not UTF-8")?;
    let mut fields = output.split('\0');
    let tree = oid(fields.next().unwrap_or_default().to_owned());
    match status.code() {
        Some(0) => Ok(Some(TreeMerge::Clean(tree?))),
        Some(1) => {
            let paths = fields
                .by_ref()
                .take_while(|f| !f.is_empty())
                .map(str::to_owned)
                .collect();
            Ok(Some(TreeMerge::Conflict(
                tree?,
                paths,
                conflict_kinds(fields),
            )))
        }
        _ => Ok(None),
    }
}

/// The largest listing [`side_wins`] reads from Git.
const SIDE_WINS_LISTING: usize = 4 * 1024 * 1024;

/// Which side wins each conflict in [`side_wins`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wins {
    /// `head`: the integration branch, when the default branch is merged
    /// back into it (`promote`).
    Ours,
    /// `theirs`: the incoming upstream (`catch-up --upstream-wins`).
    Theirs,
}

/// The merge of `theirs` into `head` where one side wins each conflict
/// between their commits: Git's `-X ours` or `-X theirs` for content, and
/// the winner's version (or its deletion) for a change against a deletion.
/// Any other kind of conflict, such as a rename against a rename, stays a
/// conflict.
pub(crate) fn side_wins(
    root: &Path,
    head: &str,
    theirs: &str,
    base: Option<&str>,
    wins: Wins,
    deadline: Instant,
) -> Result<Merge, crate::Error> {
    let (opt, winner) = match wins {
        Wins::Ours => ("ours", head),
        Wins::Theirs => ("theirs", theirs),
    };
    let base = base.map(|base| format!("--merge-base={base}"));
    let mut extra = vec!["-X", opt];
    extra.extend(base.as_deref());
    let (tree, paths, kinds) =
        match raw_merge_tree(root, &extra, [head, theirs], SIDE_WINS_LISTING, deadline)? {
            Some(TreeMerge::Clean(tree)) => return Ok(Merge::Clean(tree)),
            Some(TreeMerge::Conflict(t, p, k)) => (t, p, k),
            None => {
                return Err(format!("Git could not combine {theirs}; nothing was changed").into());
            }
        };
    let settled = |path: &String| {
        kinds
            .get(path)
            .is_some_and(|ks| ks.iter().all(|k| k == "modify/delete"))
    };
    if !paths.iter().all(settled) {
        let paths = paths.into_iter().filter(|p| !settled(p)).collect();
        return Ok(Merge::Conflict {
            paths,
            files: Vec::new(),
        });
    }
    let temp = OwnTempDir::new("side-wins")?;
    let index = temp.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let result = (|| -> Result<String, crate::Error> {
        let run = |args: &[&str]| -> Result<Vec<u8>, crate::Error> {
            let (status, out) = git::run_with_env(root, args, &env, deadline, SIDE_WINS_LISTING)?;
            if status.success() {
                Ok(out)
            } else {
                Err(format!(
                    "Git could not settle the conflict with {theirs} (git {}); nothing was changed",
                    args.first().unwrap_or(&"")
                )
                .into())
            }
        };
        run(&["read-tree", &tree])?;
        for path in &paths {
            let listed = run(&["ls-tree", "-z", winner, "--", path])?;
            let listed = String::from_utf8_lossy(&listed);
            let mut words = listed.split(['\t', ' ']);
            match (words.next(), words.next(), words.next()) {
                (Some(mode), Some("blob"), Some(id)) if !mode.is_empty() => {
                    run(&[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("{mode},{id},{path}"),
                    ])?;
                }
                _ => {
                    run(&["update-index", "--force-remove", "--", path])?;
                }
            }
        }
        let written = run(&["write-tree"])?;
        Ok(oid(String::from_utf8_lossy(&written).trim().to_owned())?)
    })();
    drop(temp);
    Ok(Merge::Clean(result?))
}

/// Merge `theirs` into `ours` in the object database: from their merge
/// base, or from `base` when given (a cherry-pick of `theirs` onto `ours`
/// when `base` is its parent).
fn merge_tree(
    root: &Path,
    ours: &str,
    theirs: &str,
    base: Option<&str>,
    deadline: Instant,
) -> Result<Merge, String> {
    let base = base.map(|b| format!("--merge-base={b}"));
    let extra: Vec<&str> = base.as_deref().into_iter().collect();
    match raw_merge_tree(root, &extra, [ours, theirs], 1024 * 1024, deadline)
        .map_err(|e| e.to_string())?
    {
        Some(TreeMerge::Clean(tree)) => Ok(Merge::Clean(tree)),
        Some(TreeMerge::Conflict(tree, paths, kinds)) => {
            let files = paths
                .iter()
                .take(CONFLICT_FILES)
                .map(|path| conflict_file(root, &tree, [ours, theirs], path, &kinds, deadline))
                .collect::<Result<_, _>>()?;
            Ok(Merge::Conflict {
                paths: paths.into_iter().take(CONFLICT_PATHS).collect(),
                files,
            })
        }
        None => Err(format!("Git could not combine {theirs}")),
    }
}

/// A commit of `tree` on `parent`, with the message in `message_file` and
/// `env` (an original author, when replaying). The committer is the owner's
/// Git identity, as for a merge.
pub(crate) fn new_commit(
    root: &Path,
    tree: &str,
    parent: &str,
    message_file: &Path,
    env: &[(&str, String)],
    deadline: Instant,
) -> Result<String, String> {
    let env: Vec<(&str, &OsStr)> = env
        .iter()
        .map(|(k, v)| (*k, OsStr::new(v.as_str())))
        .collect();
    let file = message_file.to_str().ok_or("temporary path is not UTF-8")?;
    let bytes = git::output_with_env(
        root,
        &["commit-tree", tree, "-p", parent, "-F", file],
        &env,
        deadline,
        128,
    )
    .map_err(|e| format!("{e}; a new commit needs your Git user.name and user.email"))?;
    oid(String::from_utf8_lossy(&bytes).trim().to_owned())
}

/// Replay the commits of `theirs` that `onto` lacks onto `onto`, oldest
/// first, as `git rebase` would, entirely in the object database: each is
/// a merge of the commit onto the result so far from the commit's parent,
/// keeping its author and message. A commit whose change `onto` already has
/// (`git cherry`) or that changes nothing once replayed is left out. A
/// branch with more than the remaining `MAX_REWRITTEN` commits is refused.
/// The caller refuses merge commits first.
fn replay(
    root: &Path,
    onto: &str,
    branch: &str,
    theirs: &str,
    notes: &mut crate::checks::rewrite::Notes,
    deadline: Instant,
) -> Result<Result<String, Combination>, String> {
    use langspan_core::MAX_REWRITTEN;
    let refused = |reason: String, notes: &mut crate::checks::rewrite::Notes| {
        Ok(Err(Combination::NotRebased {
            branch: branch.to_owned(),
            reason,
            notes: std::mem::take(notes),
        }))
    };
    let room = MAX_REWRITTEN.saturating_sub(notes.rebased.len());
    let range = format!("{onto}..{theirs}");
    let count: usize = text(root, &["rev-list", "--count", &range], deadline)?
        .parse()
        .map_err(|_| "Git did not count the commits".to_owned())?;
    if count > room {
        let reason = if room == MAX_REWRITTEN {
            format!(
                "it has more than {MAX_REWRITTEN} commits the target lacks; land it without --rebase"
            )
        } else {
            format!(
                "it has {count} commits the target lacks, and a rebase landing replays at most {MAX_REWRITTEN} commits across all its branches, {room} after the branches before it; land it separately, or without --rebase"
            )
        };
        return refused(reason, notes);
    }
    let cherry = text(root, &["cherry", onto, theirs], deadline)?;
    let present: BTreeSet<&str> = cherry
        .lines()
        .filter_map(|l| l.strip_prefix("- "))
        .collect();
    let listing = text(
        root,
        &["rev-list", "--reverse", "--topo-order", &range],
        deadline,
    )?;
    let scratch = crate::checks::rewrite::Scratch::new()?;
    let (mut tip, mut rewritten) = (onto.to_owned(), Vec::new());
    for commit in listing.lines().filter(|l| !l.is_empty()) {
        if present.contains(commit) {
            continue;
        }
        let Ok(parent) = text(
            root,
            &["rev-parse", "--verify", "--quiet", &format!("{commit}^1")],
            deadline,
        )
        .and_then(oid) else {
            return refused(
                format!("its commit {commit} has no parent; land it without --rebase"),
                notes,
            );
        };
        let original = match crate::checks::rewrite::original(root, commit, deadline) {
            Ok(original) => original,
            Err(why) => return refused(why, notes),
        };
        let tree = match merge_tree(root, &tip, commit, Some(&parent), deadline)? {
            Merge::Clean(tree) => tree,
            Merge::Conflict { paths, files } => {
                return Ok(Err(Combination::Conflict {
                    branch: branch.to_owned(),
                    commit: Some(commit.to_owned()),
                    paths,
                    files,
                }));
            }
        };
        if tree == tree_of(root, &tip, deadline)? {
            continue;
        }
        let message = scratch.file("message", &original.message)?;
        tip = new_commit(root, &tree, &tip, &message, &original.author, deadline)?;
        rewritten.push(langspan_core::Rewritten {
            from: commit.to_owned(),
            to: tip.clone(),
        });
    }
    if let Some(last) = notes.adapted.last_mut()
        && last.commit == theirs
    {
        match rewritten.iter().find(|r| r.from == theirs) {
            Some(replayed) => last.commit = replayed.to.clone(),
            None => {
                notes.adapted.pop();
            }
        }
    }
    notes.rebased.extend(rewritten);
    Ok(Ok(tip))
}

/// The renames between the merge base and `ours` of files `theirs` changed.
fn renames_followed(
    root: &Path,
    ours: &str,
    theirs: &str,
    branch: &str,
    deadline: Instant,
) -> Result<Vec<Rename>, String> {
    let base = oid(text(root, &["merge-base", ours, theirs], deadline)?)?;
    let diff = |extra: &[&str], to: &str| -> Result<Vec<String>, String> {
        let mut all = COMBINE_CONFIG.to_vec();
        all.extend(["diff", "--no-ext-diff", "--no-textconv", "-z"]);
        all.extend_from_slice(extra);
        all.extend([base.as_str(), to]);
        let bytes = git::output(root, &all, deadline, 1024 * 1024)?;
        let listing = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
        Ok(listing
            .split('\0')
            .filter(|field| !field.is_empty())
            .map(str::to_owned)
            .collect())
    };
    let renamed = diff(
        &["--name-status", "--find-renames", "--diff-filter=R"],
        ours,
    )?;
    let changed = diff(&["--name-only", "--no-renames"], theirs)?;
    Ok(renamed
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|[status, from, _]| status.starts_with('R') && changed.contains(from))
        .map(|[_, from, to]| Rename {
            branch: branch.into(),
            from: from.clone(),
            to: to.clone(),
        })
        .collect())
}

/// Git's conflict type per path, from `merge-tree -z` messages, keeping only
/// conflicts (`CONFLICT (contents)` becomes `contents`).
fn conflict_kinds<'a>(mut fields: impl Iterator<Item = &'a str>) -> BTreeMap<String, Vec<String>> {
    let mut kinds = BTreeMap::<String, Vec<String>>::new();
    while let Some(count) = fields.next().and_then(|c| c.parse::<usize>().ok()) {
        let paths: Vec<&str> = fields.by_ref().take(count).collect();
        let (Some(kind), Some(_message)) = (fields.next(), fields.next()) else {
            break;
        };
        let Some(kind) = kind
            .strip_prefix("CONFLICT (")
            .and_then(|k| k.strip_suffix(')'))
        else {
            continue;
        };
        for path in paths {
            let known = kinds.entry(path.to_owned()).or_default();
            if !known.iter().any(|k| k == kind) && known.len() < 4 {
                known.push(kind.chars().take(40).collect());
            }
        }
    }
    kinds
}

/// Read `rev:path` as a blob within `CONFLICT_FILE_BYTES`, or say why it
/// cannot be shown.
fn read_blob(
    root: &Path,
    rev: &str,
    path: &str,
    deadline: Instant,
) -> Result<Result<Vec<u8>, &'static str>, crate::Error> {
    let object = format!("{rev}:{path}");
    let kind = text(root, &["cat-file", "-t", &object], deadline).unwrap_or_default();
    let size = text(root, &["cat-file", "-s", &object], deadline)
        .ok()
        .and_then(|s| s.parse::<usize>().ok());
    let unshown = match (kind.as_str(), size) {
        ("blob", Some(n)) if n <= CONFLICT_FILE_BYTES => None,
        ("blob", Some(_)) => Some("larger than 1 MiB"),
        ("blob", None) => Some("its size is not known"),
        _ => Some("not in the combined tree as a file"),
    };
    if let Some(why) = unshown {
        return Ok(Err(why));
    }
    Ok(Ok(git::output(
        root,
        &["cat-file", "blob", &object],
        deadline,
        CONFLICT_FILE_BYTES,
    )?))
}

/// The conflicting hunks of `path` in the conflicted `tree`.
fn conflict_file(
    root: &Path,
    tree: &str,
    sides: [&str; 2],
    path: &str,
    kinds: &BTreeMap<String, Vec<String>>,
    deadline: Instant,
) -> Result<ConflictFile, String> {
    let mut file = ConflictFile {
        path: path.to_owned(),
        kinds: kinds.get(path).cloned().unwrap_or_default(),
        hunks: Vec::new(),
        more_hunks: 0,
        unshown: None,
    };
    let bytes = match read_blob(root, tree, path, deadline).map_err(|e| e.to_string())? {
        Ok(bytes) => bytes,
        Err(why) => {
            file.unshown = Some(why.into());
            return Ok(file);
        }
    };
    if bytes.contains(&0) {
        file.unshown = Some("binary".into());
        return Ok(file);
    }
    let (mut hunks, total, resolved) = hunks(&String::from_utf8_lossy(&bytes));
    for (index, (commit, text)) in sides.iter().zip(resolved).enumerate() {
        let map = side_lines(root, commit, path, &text, deadline)?;
        for hunk in &mut hunks {
            let side = if index == 0 {
                &mut hunk.target
            } else {
                &mut hunk.branch
            };
            side.start = map
                .as_deref()
                .and_then(|m| side.start.map(|start| map_line(m, start)));
        }
    }
    file.more_hunks = u32::try_from(total - hunks.len()).unwrap_or(u32::MAX);
    file.hunks = hunks;
    if total == 0 {
        file.unshown =
            Some("no conflicting lines: the conflict is about the file itself (see kinds)".into());
    }
    Ok(file)
}

/// One line of repository text as it is shown: no control characters, at
/// most `CONFLICT_LINE_CHARS` characters.
fn shown(line: &str) -> String {
    line.chars()
        .take(CONFLICT_LINE_CHARS)
        .map(|c| {
            if c.is_control() && c != '\t' {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

/// One `-U0` diff hunk: `(side start, side count, resolved start, resolved count)`.
type DiffHunk = (u32, u32, u32, u32);

/// The side's line for line `n` of a resolved file.
fn map_line(hunks: &[DiffHunk], n: u32) -> u32 {
    let mut shift = 0_i64;
    for &(old, old_count, new, new_count) in hunks {
        let before = if new_count == 0 {
            new < n
        } else {
            new + new_count - 1 < n
        };
        if before {
            shift += i64::from(old_count) - i64::from(new_count);
        } else if new <= n && new_count > 0 {
            return old.max(1);
        }
    }
    u32::try_from((i64::from(n) + shift).max(1)).unwrap_or(n)
}

/// Map lines of `resolved` (the merged file with this side chosen in every
/// conflict) to `commit`'s own version of `path`. `None` when that version
/// cannot be read as a text file within the bound.
fn side_lines(
    root: &Path,
    commit: &str,
    path: &str,
    resolved: &str,
    deadline: Instant,
) -> Result<Option<Vec<DiffHunk>>, String> {
    let Ok(own) = read_blob(root, commit, path, deadline).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if String::from_utf8_lossy(&own).lines().eq(resolved.lines()) {
        return Ok(Some(Vec::new()));
    }
    let temp = OwnTempDir::new("hunks").map_err(|e| e.to_string())?;
    let dir = temp.path();
    let result = (|| {
        fs::write(dir.join("side"), &own).map_err(|e| e.to_string())?;
        fs::write(dir.join("resolved"), resolved).map_err(|e| e.to_string())?;
        let args = [
            "-c",
            "diff.noprefix=false",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "-U0",
            "side",
            "resolved",
        ];
        let (status, output) =
            git::run_with_env(dir, &args, &[], deadline, 4 * CONFLICT_FILE_BYTES)?;
        if !matches!(status.code(), Some(0 | 1)) {
            return Err("Git could not compare a conflicted file with its side".to_owned());
        }
        let range = |s: &str| -> Option<(u32, u32)> {
            let (start, count) = s.split_once(',').unwrap_or((s, "1"));
            Some((start.parse().ok()?, count.parse().ok()?))
        };
        let hunks = String::from_utf8_lossy(&output)
            .lines()
            .filter_map(|line| line.strip_prefix("@@ -"))
            .map(|header| {
                let mut parts = header.split(' ');
                let (Some(old), Some(new)) = (
                    parts.next().and_then(range),
                    parts.next().and_then(|s| range(s.strip_prefix('+')?)),
                ) else {
                    return Err("Git's diff of a conflicted file was not readable".to_owned());
                };
                Ok((old.0, old.1, new.0, new.1))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(hunks))
    })();
    drop(temp);
    result
}

/// The first `CONFLICT_HUNKS` conflict-marked hunks of a merged file, how
/// many there are in all, and the file resolved to each side (the target's
/// lines in every conflict, then the branch's). Each side's `start` is a
/// line of that resolved file.
fn hunks(merged: &str) -> (Vec<Hunk>, usize, [String; 2]) {
    let marker = |line: &str, byte: u8| line.len() >= 7 && line.bytes().take(7).all(|b| b == byte);
    let side = |start: u32| Side {
        start: Some(start),
        lines: 0,
        text: Vec::new(),
    };
    let record = |count: &mut u32, text: &mut String, side: &mut Side, line: &str| {
        *count += 1;
        text.push_str(line);
        text.push('\n');
        side.lines += 1;
        if side.text.len() < CONFLICT_LINES {
            side.text.push(shown(line));
        }
    };
    enum At {
        Outside,
        Target(Hunk),
        Base(Hunk),
        Branch(Hunk),
    }
    let (mut target_line, mut branch_line) = (0_u32, 0_u32);
    let (mut kept, mut total) = (Vec::new(), 0);
    let (mut target_text, mut branch_text) = (String::new(), String::new());
    let mut at = At::Outside;
    for line in merged.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        at = match at {
            At::Outside if marker(line, b'<') => At::Target(Hunk {
                target: side(target_line + 1),
                branch: side(branch_line + 1),
            }),
            At::Outside => {
                target_line += 1;
                branch_line += 1;
                for text in [&mut target_text, &mut branch_text] {
                    text.push_str(line);
                    text.push('\n');
                }
                At::Outside
            }
            At::Target(hunk) | At::Base(hunk)
                if marker(line, b'=') && line.bytes().all(|b| b == b'=') =>
            {
                At::Branch(hunk)
            }
            At::Target(hunk) if marker(line, b'|') => At::Base(hunk),
            At::Base(hunk) => At::Base(hunk),
            At::Target(mut hunk) => {
                record(&mut target_line, &mut target_text, &mut hunk.target, line);
                At::Target(hunk)
            }
            At::Branch(hunk) if marker(line, b'>') => {
                total += 1;
                if kept.len() < CONFLICT_HUNKS {
                    kept.push(hunk);
                }
                At::Outside
            }
            At::Branch(mut hunk) => {
                record(&mut branch_line, &mut branch_text, &mut hunk.branch, line);
                At::Branch(hunk)
            }
        };
    }
    (kept, total, [target_text, branch_text])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    Exited(i32),
    /// Killed by a signal or at the time limit: no result.
    Unfinished,
}

fn spawn_group(
    dir: &Path,
    argv: &[String],
    env: &[(&str, &Path)],
    stdout: Stdio,
    stderr: Stdio,
) -> Result<(Child, ProcessGroup), crate::Error> {
    let (program, args) = argv.split_first().ok_or("give a command after --")?;
    crate::process::group::spawn(
        Command::new(program)
            .args(args)
            .envs(env.iter().copied())
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr),
    )
    .map_err(|e| format!("cannot start {program:?}: {e}").into())
}

/// Run the owner's check command in `dir`, without a shell. Its output goes
/// to standard error, because standard output is reserved for results.
pub(crate) fn run_command(
    dir: &Path,
    argv: &[String],
    limit: Duration,
    state_dir: &Path,
) -> Result<(Ran, u64), String> {
    run_reading(dir, argv, limit, Some(state_dir)).map(|(ran, duration_ms, _)| (ran, duration_ms))
}

/// Run the owner's check command in `dir`, without a shell, and return its
/// combined output as well, passed on to standard error as it comes: `None`
/// when it was longer than `test_output::MAX_OUTPUT_BYTES`, or did not end
/// within a second of the command's process group.
pub fn run_command_reading(
    dir: &Path,
    argv: &[String],
    limit: Duration,
) -> Result<(Ran, u64, Option<Vec<u8>>), String> {
    run_reading(dir, argv, limit, None)
}

fn run_reading(
    dir: &Path,
    argv: &[String],
    limit: Duration,
    coordinator: Option<&Path>,
) -> Result<(Ran, u64, Option<Vec<u8>>), String> {
    use std::io::{Read, Write};
    let pipe_err = |e| format!("cannot create a pipe for the check's output: {e}");
    let (mut reader, writer) = std::io::pipe().map_err(pipe_err)?;
    let error_writer = writer.try_clone().map_err(pipe_err)?;
    let started = Instant::now();
    let (mut child, group) = spawn_group(dir, argv, &[], writer.into(), error_writer.into())
        .map_err(|e| e.to_string())?;
    let (done, read) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    let reading = std::thread::Builder::new()
        .name("langspan-check-output".into())
        .spawn(move || {
            let mut kept = Some(Vec::new());
            let mut buffer = [0_u8; 8192];
            let mut stderr = std::io::stderr();
            while let Ok(count) = reader.read(&mut buffer)
                && count > 0
            {
                let Some(got) = buffer.get(..count) else {
                    break;
                };
                let _ = stderr.write_all(got);
                if let Some(bytes) = &mut kept {
                    bytes.extend_from_slice(got);
                    if bytes.len() > crate::checks::test_output::MAX_OUTPUT_BYTES {
                        kept = None;
                    }
                }
            }
            let _ = done.send(kept);
        });
    if let Err(error) = reading {
        let _ = child.kill();
        let _ = child.wait();
        let _ = group.kill();
        return Err(format!("cannot read the check's output: {error}"));
    }
    let (ran, duration_ms) =
        wait_bounded(&mut child, &group, started, limit, coordinator).map_err(|e| e.to_string())?;
    let output = read.recv_timeout(Duration::from_secs(1)).ok().flatten();
    Ok((ran, duration_ms, output))
}

/// As [`run_command`], with its combined output written to `log` instead
/// of standard error, for `land COMMIT...` (issue #725), and `env` added to
/// its environment.
pub(crate) fn run_command_logged(
    dir: &Path,
    argv: &[String],
    limit: Duration,
    log: &fs::File,
    env: &[(&str, &Path)],
) -> Result<(Ran, u64), crate::Error> {
    let sink = || {
        log.try_clone()
            .map_err(|e| format!("cannot write the check's output to its log: {e}"))
    };
    let started = Instant::now();
    let (mut child, group) = spawn_group(dir, argv, env, sink()?.into(), sink()?.into())?;
    Ok(wait_bounded(&mut child, &group, started, limit, None)?)
}

/// Wait for `child` until `limit` has passed since `started`, then stop
/// its whole process group: whatever it left running, on time-out or after
/// a normal exit, would go on changing the tree after its result was taken.
fn wait_bounded(
    child: &mut Child,
    group: &ProcessGroup,
    started: Instant,
    limit: Duration,
    coordinator: Option<&Path>,
) -> std::io::Result<(Ran, u64)> {
    let mut next_probe = Duration::from_secs(1);
    let ran = loop {
        if let Some(state_dir) = coordinator
            && started.elapsed() >= next_probe
        {
            if matches!(crate::ipc::autostart::running(state_dir), Ok(false)) {
                let _ = group.kill();
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::other(
                    "coordination unavailable: the coordinator stopped during the check",
                ));
            }
            next_probe = started.elapsed() + Duration::from_secs(1);
        }
        match child.try_wait()? {
            Some(status) => break status.code().map(Ran::Exited).unwrap_or(Ran::Unfinished),
            None if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                break Ran::Unfinished;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = group.kill();
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok((ran, duration_ms))
}

/// Check out `commit` into a temporary detached worktree, run `body` there,
/// and remove it again whatever happened.
pub(crate) fn with_checkout<T>(
    root: &Path,
    commit: &str,
    deadline: Instant,
    body: impl FnOnce(&Path) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let own = OwnTempDir::new("check")?;
    let dir = own.path().join("checkout");
    let path = dir.to_str().ok_or("temporary directory is not UTF-8")?;
    let added = git::network(
        root,
        &["worktree", "add", "--detach", "--quiet", path, commit],
        deadline,
    );
    let result = match added {
        Ok((status, _)) if status.success() => body(&dir),
        Ok((_, said)) => Err(format!(
            "Git could not create a temporary checkout of the combined result. Git said: \"{said}\""
        )
        .into()),
        Err(e) => Err(e.into()),
    };
    let removal = Instant::now() + Duration::from_secs(30);
    let _ = git::run_network(root, &["worktree", "remove", "--force", path], removal);
    drop(own);
    let _ = git::run_network(root, &["worktree", "prune"], removal);
    result
}

/// Run `body` in a temporary checkout of `commit` that holds only
/// `paths` (directories or files; those `commit` lacks are skipped), so a
/// gate that reads anything else from it fails instead of finding a whole
/// project there (issue #1886).
pub(crate) fn with_policy_checkout<T>(
    root: &Path,
    commit: &str,
    paths: &[String],
    deadline: Instant,
    body: impl FnOnce(&Path) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let own = OwnTempDir::new("policy")?;
    let dir = own.path().join("checkout");
    let path = dir.to_str().ok_or("temporary directory is not UTF-8")?;
    let added = git::network(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            "--no-checkout",
            "--quiet",
            path,
            commit,
        ],
        deadline,
    );
    let result = match added {
        Ok((status, _)) if status.success() => (|| {
            let source = format!("--source={commit}");
            let mut args = vec!["restore", &source, "--staged", "--worktree", "--"];
            let present = |path: &&String| {
                let object = format!("{commit}:{path}");
                git::output(root, &["cat-file", "-e", &object], deadline, 0).is_ok()
            };
            let specs: Vec<String> = paths
                .iter()
                .filter(present)
                .map(|p| format!(":(literal){p}"))
                .collect();
            if specs.is_empty() {
                return body(&dir);
            }
            args.extend(specs.iter().map(String::as_str));
            let (status, said) = git::network(&dir, &args, deadline)?;
            if !status.success() {
                return Err(format!(
                    "Git could not check the gate's policy out of {commit}. Git said: \"{said}\""
                )
                .into());
            }
            body(&dir)
        })(),
        Ok((_, said)) => Err(format!(
            "Git could not create a temporary checkout of the gate's policy. Git said: \"{said}\""
        )
        .into()),
        Err(e) => Err(e.into()),
    };
    let removal = Instant::now() + Duration::from_secs(30);
    let _ = git::run_network(root, &["worktree", "remove", "--force", path], removal);
    drop(own);
    let _ = git::run_network(root, &["worktree", "prune"], removal);
    result
}

/// The remote's tip of `onto` as the remote reports it now (`git
/// ls-remote`), without fetching or changing any local ref. `None` when the
/// remote has no such branch.
pub(crate) fn remote_branch_tip(
    root: &Path,
    remote: &str,
    onto: &str,
    deadline: Instant,
) -> Result<Option<String>, String> {
    let branch = format!("refs/heads/{}", revision(onto)?);
    let (status, bytes) = git::run_network_output(
        root,
        &["ls-remote", revision(remote)?, &branch],
        deadline,
        64 * 1024,
    )?;
    if !status.success() {
        return Err(format!("could not ask {remote:?} for {branch}"));
    }
    let listing = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
    listing
        .lines()
        .find_map(|line| line.split_once('\t').filter(|(_, name)| *name == branch))
        .map(|(id, _)| oid(id.to_owned()))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};

    #[test]
    fn a_checkout_git_refuses_names_gits_own_reason() {
        let repo = std::env::temp_dir().join(format!(
            "ls-integrate-checkout-{:016x}",
            RandomState::new().hash_one(())
        ));
        fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let ran = Command::new("git").arg("-C").arg(&repo).args(args).output();
            assert!(ran.unwrap().status.success(), "git {args:?}");
        };
        git(&["init", "--quiet"]);
        let missing = "1".repeat(40);
        let deadline = Instant::now() + Duration::from_secs(30);
        let refused = with_checkout(&repo, &missing, deadline, |_| -> Result<(), crate::Error> {
            panic!("no checkout to run in")
        });
        let _ = fs::remove_dir_all(&repo);
        let said = refused.unwrap_err().to_string();
        assert!(
            said.contains("Git could not create a temporary checkout"),
            "{said}"
        );
        let git_said = said.split_once("Git said: ").map_or("", |(_, rest)| rest);
        assert!(git_said.contains(&missing), "{said}");
    }
}
