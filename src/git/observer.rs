//! Bounded, read-only observations of physical Git workspaces.

#[cfg(unix)]
pub(crate) mod memo;
#[cfg(unix)]
mod rules;
#[cfg(unix)]
mod tree;

use crate::git::oid::Oid;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
    time::Instant,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub root: String,
    pub common_dir: String,
    pub head: Option<String>,
    pub head_tree: Option<String>,
    pub branch: Option<String>,
    pub files: BTreeMap<String, FileVersion>,
    pub branches: Vec<BranchRecord>,
    /// What this scan listed but did not version, counted by reason.
    pub coverage: langspan_core::ScanCoverage,
    /// Every listed path this scan did not version, for the comparison with
    /// the previous scan only: none of them is a deletion. Not persisted.
    #[serde(skip)]
    pub unobserved: BTreeSet<String>,
    /// The working-tree files among `unobserved` that this scan did not
    /// read, and why: for the index's blind-spots answer. Not persisted.
    #[serde(skip)]
    pub unread: BTreeMap<String, Unread>,
    /// The blob at `head` of each dirty regular file that `head` holds, for
    /// the index's in-flight comparison (roadmap C7). Not persisted.
    #[serde(skip)]
    pub head_objects: BTreeMap<String, String>,
    /// When the scan began reading, on the clock the core is told: a session
    /// that reported a file since then is newer than this scan's read of it.
    /// Set by the daemon's reader; not persisted.
    #[serde(skip)]
    pub scanned_from_ms: Option<u64>,
}

/// Why a scan listed a working-tree file but did not read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// Over the scan's per-file byte bound.
    TooLarge,
    /// Not read yet, or past the scan's file or byte bound.
    Omitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Regular,
    Symlink,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileVersion {
    pub digest: Option<String>,
    pub kind: FileKind,
    pub dirty: bool,
    /// Unmerged in the index: a merge, rebase, cherry-pick or stash pop
    /// stopped on this path.
    #[serde(default, skip_serializing_if = "is_false")]
    pub conflicted: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRecord {
    pub name: String,
    pub commit: String,
    pub tree: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub before: Option<FileVersion>,
    pub after: Option<FileVersion>,
    /// No earlier version is known: there is no previous scan, or the
    /// previous scan was partial and did not version this path.
    pub before_unknown: bool,
}

/// The first three bound what a scan versions: past them it is partial and
/// says so. The last two bound what it lists: past them it fails. A project
/// may have any number of files and bytes: by default a scan is bounded in
/// time alone, and the next one goes on where it stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Files versioned per scan, changed ones first.
    pub max_files: usize,
    /// A larger file is listed as too large and not read.
    pub max_file_bytes: usize,
    /// Content read per scan.
    pub max_total_bytes: u64,
    /// The longest record of a Git listing, and the most of any other answer.
    pub max_git_output_bytes: usize,
    pub max_branches: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_files: usize::MAX,
            max_file_bytes: 4 * 1024 * 1024,
            max_total_bytes: u64::MAX,
            max_git_output_bytes: 4 * 1024 * 1024,
            max_branches: 1024,
        }
    }
}

/// What groups the worktrees of one repository: a digest of their shared Git
/// common directory, never the path itself.
pub(crate) fn repository_id(common_dir: &str) -> String {
    let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(common_dir.as_bytes()));
    format!("local-{}", &digest[..32])
}

/// Whether two workspace roots name the same directory now: equal once
/// symbolic links are resolved, and the same device and inode. A registered
/// root is kept as given, so a checkout reached through a link (a moved
/// folder with a link left at its old path, or a home directory reached
/// through one) matches the canonical root Git reports. A root that does
/// not resolve matches nothing. Every comparison of a registered root with
/// a resolved one uses this.
pub fn same_root(a: &Path, b: &Path) -> bool {
    let (Ok(resolved_a), Ok(resolved_b)) = (std::fs::canonicalize(a), std::fs::canonicalize(b))
    else {
        return false;
    };
    if resolved_a != resolved_b {
        return false;
    }
    let (Ok(meta_a), Ok(meta_b)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta_a.is_dir() && meta_a.dev() == meta_b.dev() && meta_a.ino() == meta_b.ino()
    }
    #[cfg(not(unix))]
    {
        meta_a.is_dir() && meta_b.is_dir()
    }
}

/// Whether the object database of the checkout at `root` holds the commit
/// `oid`, read as the observer runs Git (no fsmonitor program, no replace
/// refs). An error is the reason Git could not be asked.
pub fn holds_commit(root: &Path, oid: &str, deadline: Instant) -> Result<bool, String> {
    let object = format!("{oid}^{{commit}}");
    let arguments = [
        "--no-replace-objects",
        "-c",
        "core.fsmonitor=false",
        "cat-file",
        "-e",
        &object,
    ];
    Ok(
        crate::git::run_with_env(root, &arguments, &[], deadline, 256)?
            .0
            .success(),
    )
}

pub fn scan(root: &Path, deadline: Instant) -> Result<Snapshot, String> {
    scan_with_limits(root, deadline, Limits::default())
}

pub fn scan_with_limits(
    root: &Path,
    deadline: Instant,
    limits: Limits,
) -> Result<Snapshot, String> {
    #[cfg(not(unix))]
    {
        let _ = (root, limits);
        check_deadline(deadline)?;
        Err("Git observer requires Unix".into())
    }
    #[cfg(unix)]
    {
        let snapshot = scan_with_memo(root, deadline, limits, &mut memo::Memo::default())?;
        Ok(std::sync::Arc::unwrap_or_clone(snapshot))
    }
}

/// The paths a scan looks at, in order, and what it lists without looking.
#[cfg(unix)]
struct Candidates {
    paths: Vec<String>,
    coverage: langspan_core::ScanCoverage,
    /// Submodules and sparse files.
    unobserved: BTreeSet<String>,
}

#[cfg(unix)]
impl Listing {
    fn candidates(&self, untracked: &BTreeSet<String>) -> Candidates {
        let mut found = Candidates {
            paths: Vec::with_capacity(self.index.len() + untracked.len()),
            coverage: langspan_core::ScanCoverage::default(),
            unobserved: BTreeSet::new(),
        };
        let mut others: BTreeSet<&String> = untracked.iter().collect();
        others.extend(self.head_files.keys());
        let mut others = others.into_iter().peekable();
        let mut indexed = self.index.keys().peekable();
        while let Some(path) = match (indexed.peek(), others.peek()) {
            (Some(a), Some(b)) => Some(*a.min(b)),
            (a, b) => a.or(b).copied(),
        } {
            indexed.next_if_eq(&path);
            others.next_if_eq(&path);
            let entry = self.index.get(path);
            let head = self.head_files.get(path).and_then(Option::as_ref);
            if entry
                .map(|indexed| &indexed.entry)
                .into_iter()
                .chain(head)
                .any(|entry| entry.mode == Mode::Gitlink)
            {
                found.coverage.submodules += 1;
                if found.coverage.submodule_paths.len() < langspan_core::COVERAGE_PATHS {
                    found.coverage.submodule_paths.push(path.clone());
                }
                found.unobserved.insert(path.clone());
            } else if entry.is_some_and(|indexed| indexed.skip_worktree) {
                found.coverage.skip_worktree += 1;
                found.unobserved.insert(path.clone());
            } else {
                found.paths.push(path.clone());
            }
        }
        found
    }

    /// Whether the index alone shows `path` as different from `HEAD`.
    fn changed(&self, path: &str) -> bool {
        self.head_files.contains_key(path) || !self.index.contains_key(path)
    }

    /// What was read at `path` as a scan reports it, and the blob `HEAD` has
    /// there when a regular file differs from it.
    fn version(&self, path: &str, read: Option<&ReadFile>) -> (FileVersion, Option<String>) {
        let indexed = self.index.get(path);
        let clean = |read: &ReadFile| {
            indexed.is_some_and(|indexed| {
                let entry = &indexed.entry;
                !self.changed(path)
                    && read.kind == entry.kind()
                    && (read.kind != FileKind::Regular
                        || read.executable == (entry.mode == Mode::Executable))
                    && read.blob.as_deref() == Some(&*entry.object)
            })
        };
        let version = FileVersion {
            digest: read.map(|read| crate::ids::sha256::hex(&read.digest)),
            kind: read.map_or(FileKind::Missing, |read| read.kind),
            dirty: !read.is_some_and(clean),
            conflicted: indexed.is_some_and(|indexed| indexed.conflicted),
        };
        let head = match self.head_files.get(path) {
            Some(head) => head.as_ref(),
            None => indexed.map(|indexed| &indexed.entry),
        };
        let object = head
            .filter(|head| {
                version.dirty
                    && version.kind == FileKind::Regular
                    && matches!(head.mode, Mode::File | Mode::Executable)
            })
            .map(|head| head.object.to_string());
        (version, object)
    }
}

#[cfg(unix)]
fn open_root(root: &Path) -> Result<rustix::fd::OwnedFd, crate::git::GitError> {
    use rustix::fs::{Mode, OFlags};
    Ok(rustix::fs::open(
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("cannot open physical workspace: {error}"))?)
}

/// How often a scan looks again when Git's own files move under it.
#[cfg(unix)]
const LOOKS: usize = 3;

/// `scan_with_limits`, reading only what changed since the scan that last
/// used `memo`. Once every file has been read its answer is the one a scan
/// without a memo gives; until then it names what is still unread. What a
/// scan that fails has learnt is kept for the next.
#[cfg(unix)]
pub(crate) fn scan_with_memo(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    memo: &mut memo::Memo,
) -> Result<std::sync::Arc<Snapshot>, crate::git::GitError> {
    check_deadline(deadline)?;
    memo.limit(limits);
    for _ in 0..LOOKS {
        if !memo.look(root, deadline)? {
            continue;
        }
        let snapshot = memo.read(deadline)?;
        if memo.still(deadline)? {
            return Ok(memo.publish(snapshot));
        }
    }
    Err(
        "Git repository metadata changed during observation; observation is incomplete; retry"
            .into(),
    )
}

#[cfg(unix)]
pub(crate) fn regular_content(
    root: &Path,
    path: &str,
    max: usize,
    deadline: Instant,
) -> Option<(String, Vec<u8>)> {
    path_text(path.as_bytes()).ok()?;
    let directory = open_root(root).ok()?;
    let limits = Limits {
        max_file_bytes: max,
        ..Limits::default()
    };
    let mut bytes = Vec::new();
    match observe_file(&directory, path, deadline, limits, None, &mut bytes).ok()?? {
        Content::Read(read) if read.kind == FileKind::Regular => {
            Some((crate::ids::sha256::hex(&read.digest), bytes))
        }
        _ => None,
    }
}
#[cfg(not(unix))]
pub(crate) fn regular_content(
    _root: &Path,
    _path: &str,
    _max: usize,
    _deadline: Instant,
) -> Option<(String, Vec<u8>)> {
    None
}

pub(crate) fn worktree_changes(
    root: &Path,
    expected_repository: &str,
    deadline: Instant,
) -> Option<BTreeSet<String>> {
    let identity = crate::git::identity(root, deadline).ok()?;
    if !same_root(root, &identity.root)
        || repository_id(identity.common_dir.to_str()?) != expected_repository
    {
        return None;
    }
    changed_paths(&identity.root, deadline, Limits::default()).ok()
}

/// The paths `git status` reports as changed: staged, modified in the
/// working tree, unmerged or untracked. Submodules are ignored and every
/// configured filter is switched off, so no repository program runs.
fn changed_paths(
    root: &Path,
    deadline: Instant,
    limits: Limits,
) -> Result<BTreeSet<String>, crate::git::GitError> {
    let mut changed = BTreeSet::new();
    status(root, &[], &[], deadline, limits, |_, path| {
        changed.insert(path_text(path)?);
        Ok(())
    })?;
    Ok(changed)
}

/// Each path `git status` names, with its two letters: of everything, or of
/// what is at or below `only`.
fn status(
    root: &Path,
    options: &[&str],
    only: &[&str],
    deadline: Instant,
    limits: Limits,
    mut each: impl FnMut(&[u8], &[u8]) -> Result<(), String>,
) -> Result<(), crate::git::GitError> {
    let overrides = crate::git::filter_overrides(root, deadline)?;
    let mut arguments: Vec<&str> = overrides.iter().map(String::as_str).collect();
    arguments.extend([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--no-renames",
    ]);
    arguments.extend(options);
    arguments.push("--");
    arguments.extend(only);
    git_records(root, &arguments, deadline, limits, |record| {
        match record.split_at_checked(3) {
            Some((letters, path)) if letters.ends_with(b" ") && !path.is_empty() => {
                each(letters, path)
            }
            _ => Err("Git status enumeration is malformed".into()),
        }
    })
}

/// Content observations carry no author. A hook can be related evidence only;
/// its presence must not change this diff into an authorship assertion.
pub fn diff(previous: &Option<Snapshot>, current: &Snapshot) -> Vec<Change> {
    diff_from(previous.as_ref(), current)
}

pub(crate) fn diff_from(previous: Option<&Snapshot>, current: &Snapshot) -> Vec<Change> {
    let Some(previous) = previous.filter(|previous| {
        previous.root == current.root && previous.common_dir == current.common_dir
    }) else {
        return current
            .files
            .iter()
            .filter(|(_, version)| version.dirty || version.kind == FileKind::Missing)
            .map(|(path, version)| Change {
                path: path.clone(),
                before: None,
                after: Some(version.clone()),
                before_unknown: true,
            })
            .collect();
    };
    let previous_partial = previous.coverage.is_partial();
    let (mut old, mut new) = (
        previous.files.iter().peekable(),
        current.files.iter().peekable(),
    );
    let mut changes = Vec::new();
    loop {
        let path = match (old.peek(), new.peek()) {
            (Some((a, _)), Some((b, _))) => *a.min(b),
            (Some((path, _)), None) | (None, Some((path, _))) => *path,
            (None, None) => return changes,
        };
        let before = old
            .next_if(|(at, _)| *at == path)
            .map(|(_, version)| version);
        let after = new
            .next_if(|(at, _)| *at == path)
            .map(|(_, version)| version);
        let before_unknown = before.is_none() && previous_partial;
        let changed = match after {
            None => before.is_some() && !current.unobserved.contains(path),
            Some(after) if before_unknown => after.dirty || after.kind == FileKind::Missing,
            Some(_) => true,
        };
        if changed && (before_unknown || content_identity(before) != content_identity(after)) {
            changes.push(Change {
                path: path.clone(),
                before: before.cloned(),
                after: after.cloned(),
                before_unknown,
            });
        }
    }
}

fn content_identity(version: Option<&FileVersion>) -> Option<(FileKind, Option<&str>)> {
    version
        .filter(|version| version.kind != FileKind::Missing)
        .map(|version| (version.kind, version.digest.as_deref()))
}

fn check_deadline(deadline: Instant) -> Result<(), String> {
    if Instant::now() >= deadline {
        Err("Git observation deadline elapsed; observation is incomplete".into())
    } else {
        Ok(())
    }
}

/// Repository configuration must not execute fsmonitor or clean filters, and
/// raw objects are read, never through a filter or a replacement.
const SAFE: [&str; 6] = [
    "--no-replace-objects",
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
];

fn git_output(
    root: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, String> {
    crate::git::output(root, &[&SAFE, args].concat(), deadline, limit).map_err(String::from)
}

fn git_records(
    root: &Path,
    args: &[&str],
    deadline: Instant,
    limits: Limits,
    each: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), crate::git::GitError> {
    crate::git::records(
        root,
        &[&SAFE, args].concat(),
        deadline,
        limits.max_git_output_bytes,
        each,
    )
}

/// What Git's index and refs say.
#[derive(PartialEq, Eq)]
struct Listing {
    head: Option<String>,
    head_tree: Option<String>,
    branch: Option<String>,
    branches: Vec<BranchRecord>,
    index: BTreeMap<String, Indexed>,
    /// What `HEAD` holds at each path where the index does not hold the same.
    head_files: BTreeMap<String, Option<Entry>>,
}

fn listing(root: &Path, deadline: Instant, limits: Limits) -> Result<Listing, String> {
    let output = |args: &[&str]| git_output(root, args, deadline, limits.max_git_output_bytes);
    // These forms succeed with empty output for unborn/detached states, so no
    // failed Git command is accidentally reinterpreted as a missing HEAD.
    let head = optional_line(output(&["rev-parse", "--revs-only", "HEAD"])?)?;
    if let Some(head) = &head {
        validate_object(head)?;
    }
    let head_tree = match &head {
        Some(head) => {
            let revision = format!("{head}^{{tree}}");
            let tree = optional_line(output(&["rev-parse", "--verify", &revision])?)?
                .ok_or("Git HEAD tree is missing; observation is incomplete")?;
            validate_object(&tree)?;
            Some(tree)
        }
        None => None,
    };
    let branch = optional_line(output(&["branch", "--show-current"])?)?;
    let branches = parse_branches(
        &output(&[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname)%00%(objectname)%00%(tree)%00",
            "refs/heads/",
        ])?,
        limits.max_branches,
    )?;
    let index = index(root, deadline, limits)?;
    let head_files = match &head {
        Some(head) => staged(root, head, &index, deadline, limits)?,
        None => index.keys().map(|path| (path.clone(), None)).collect(),
    };
    Ok(Listing {
        head,
        head_tree,
        branch,
        branches,
        index,
        head_files,
    })
}

fn optional_line(bytes: Vec<u8>) -> Result<Option<String>, String> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| "Git metadata is not UTF-8; observation is incomplete")?;
    let line = text
        .strip_suffix('\n')
        .ok_or("Git metadata line is incomplete")?;
    if line.contains(['\n', '\0']) {
        return Err("Git metadata line is malformed".into());
    }
    Ok((!line.is_empty()).then(|| line.to_owned()))
}

fn validate_object(object: &str) -> Result<(), String> {
    if !Oid::is_valid(object) {
        return Err("Git object identity is malformed; observation is incomplete".into());
    }
    Ok(())
}

fn path_text(bytes: &[u8]) -> Result<String, String> {
    let path = std::str::from_utf8(bytes)
        .map_err(|_| "Git file path is not UTF-8; observation is incomplete")?;
    if path.is_empty()
        || Path::new(path)
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(
            "Git file path is not a relative workspace path; observation is incomplete".into(),
        );
    }
    Ok(path.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    File,
    Executable,
    Symlink,
    /// A submodule commit.
    Gitlink,
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    object: Box<str>,
    mode: Mode,
}

impl Entry {
    fn new(mode: &str, object: &str) -> Result<Self, String> {
        validate_object(object)?;
        let mode = match mode {
            "100644" => Mode::File,
            "100755" => Mode::Executable,
            "120000" => Mode::Symlink,
            "160000" => Mode::Gitlink,
            _ => {
                return Err(
                    "Git index entry type is unsupported; observation is incomplete".into(),
                );
            }
        };
        Ok(Self {
            object: object.into(),
            mode,
        })
    }

    fn kind(&self) -> FileKind {
        match self.mode {
            Mode::Symlink => FileKind::Symlink,
            Mode::File | Mode::Executable | Mode::Gitlink => FileKind::Regular,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Indexed {
    entry: Entry,
    conflicted: bool,
    /// Outside a sparse checkout (`S` in `ls-files -t`).
    skip_worktree: bool,
}

/// The space-separated fields of a record and the path after its tab.
fn fields(record: &[u8]) -> Result<(Vec<&str>, &[u8]), String> {
    let malformed = "Git enumeration is malformed";
    let tab = record
        .iter()
        .position(|byte| *byte == b'\t')
        .ok_or(malformed)?;
    let (metadata, path) = record.split_at(tab);
    let metadata = std::str::from_utf8(metadata).map_err(|_| malformed)?;
    Ok((
        metadata.split_ascii_whitespace().collect(),
        path.strip_prefix(b"\t").unwrap_or(path),
    ))
}

fn index(
    root: &Path,
    deadline: Instant,
    limits: Limits,
) -> Result<BTreeMap<String, Indexed>, crate::git::GitError> {
    let mut entries: BTreeMap<String, Indexed> = BTreeMap::new();
    let arguments = ["ls-files", "--cached", "--stage", "-t", "-z"];
    git_records(root, &arguments, deadline, limits, |record| {
        let (fields, path) = fields(record)?;
        let [status, mode, object, stage @ ("0" | "1" | "2" | "3")] = fields[..] else {
            return Err("Git index enumeration is malformed".into());
        };
        if !matches!(status, "H" | "M" | "S") {
            return Err("Git index entry status is unsupported; observation is incomplete".into());
        }
        let entry = Entry::new(mode, object)?;
        entries
            .entry(path_text(path)?)
            .and_modify(|existing| existing.conflicted = true)
            .or_insert(Indexed {
                entry,
                conflicted: stage != "0",
                skip_worktree: status == "S",
            });
        Ok(())
    })?;
    Ok(entries)
}

/// What `head` holds at each path where `index` does not hold the same.
fn staged(
    root: &Path,
    head: &str,
    index: &BTreeMap<String, Indexed>,
    deadline: Instant,
    limits: Limits,
) -> Result<BTreeMap<String, Option<Entry>>, crate::git::GitError> {
    let mut differs = BTreeMap::new();
    let mut entry = None;
    let arguments = [
        "diff-index",
        "--cached",
        "--raw",
        "-z",
        "--no-renames",
        "--no-abbrev",
        "--ita-visible-in-index",
        "--ignore-submodules=none",
        head,
        "--",
    ];
    git_records(root, &arguments, deadline, limits, |record| {
        let Some(old) = entry.take() else {
            let malformed = "Git index comparison is malformed";
            let text = std::str::from_utf8(record).map_err(|_| malformed)?;
            let fields: Vec<_> = text.split_ascii_whitespace().collect();
            let [mode, _, object, _, _] = fields[..] else {
                return Err(malformed.into());
            };
            entry = Some(match mode {
                ":000000" => None,
                _ => Some(Entry::new(mode.trim_start_matches(':'), object)?),
            });
            return Ok(());
        };
        differs.insert(path_text(record)?, old);
        Ok(())
    })?;
    let conflicted: Vec<_> = index
        .iter()
        .filter(|(_, indexed)| indexed.conflicted)
        .map(|(path, _)| path.as_str())
        .collect();
    differs.extend(conflicted.iter().map(|path| ((*path).to_owned(), None)));
    for paths in conflicted.chunks(NAMES_PER_CALL) {
        for (path, entry) in tree_entries(root, head, paths, deadline, limits)? {
            differs.insert(path, Some(entry));
        }
    }
    Ok(differs)
}

/// Paths named to one Git process.
const NAMES_PER_CALL: usize = 256;

/// What `tree` holds at each of `paths`, where it holds a file.
fn tree_entries(
    root: &Path,
    tree: &str,
    paths: &[&str],
    deadline: Instant,
    limits: Limits,
) -> Result<Vec<(String, Entry)>, crate::git::GitError> {
    let mut entries = Vec::new();
    let mut arguments = vec!["ls-tree", "-z", "--full-tree", tree, "--"];
    arguments.extend(paths);
    git_records(root, &arguments, deadline, limits, |record| {
        let (fields, path) = fields(record)?;
        match fields[..] {
            [mode, "blob" | "commit", object] => {
                entries.push((path_text(path)?, Entry::new(mode, object)?));
                Ok(())
            }
            [_, "tree", _] => Ok(()),
            _ => Err("Git tree enumeration is malformed".into()),
        }
    })?;
    Ok(entries)
}

fn parse_branches(bytes: &[u8], limit: usize) -> Result<Vec<BranchRecord>, String> {
    let mut branches = Vec::new();
    if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        return Err("Git branch enumeration is incomplete".into());
    }
    for record in bytes
        .split(|byte| *byte == b'\n')
        .filter(|record| !record.is_empty())
    {
        let fields: Vec<_> = record.split(|byte| *byte == 0).collect();
        if fields.len() != 4 || !fields[3].is_empty() {
            return Err("Git branch enumeration is malformed".into());
        }
        let text =
            |bytes| std::str::from_utf8(bytes).map_err(|_| "Git branch metadata is not UTF-8");
        let name = text(fields[0])?
            .strip_prefix("refs/heads/")
            .ok_or("Git returned a non-local branch")?;
        let commit = text(fields[1])?;
        let tree = text(fields[2])?;
        validate_object(commit)?;
        validate_object(tree)?;
        if name.is_empty() {
            return Err("Git branch name is empty".into());
        }
        branches.push(BranchRecord {
            name: name.into(),
            commit: commit.into(),
            tree: tree.into(),
        });
        if branches.len() > limit {
            return Err("Git branch-count bound exceeded; observation is incomplete".into());
        }
    }
    Ok(branches)
}

/// What a scan found at a path.
#[cfg(unix)]
enum Content {
    Missing,
    /// Over the per-file bound: not read.
    TooLarge,
    Read(ReadFile),
}

#[cfg(unix)]
struct ReadFile {
    digest: [u8; 32],
    kind: FileKind,
    executable: bool,
    /// The bytes as a Git blob ID, when the caller asked for one.
    blob: Option<Box<str>>,
}

/// The Git blob ID of `bytes` in a repository whose object IDs have
/// `object_length` hexadecimal characters: SHA-1 (40) or SHA-256 (64).
pub(crate) fn blob_id(bytes: &[u8], object_length: usize) -> Option<String> {
    let header = format!("blob {}\0", bytes.len());
    match object_length {
        40 => Some(crate::ids::sha256::hex(&crate::git::sha1::digest(&[
            header.as_bytes(),
            bytes,
        ]))),
        64 => {
            let mut object = header.into_bytes();
            object.extend_from_slice(bytes);
            Some(crate::ids::sha256::hex(&crate::ids::sha256::digest(
                &object,
            )))
        }
        _ => None,
    }
}

/// What is at `path` now, its content left in `bytes`; `None` when it changed
/// while it was read.
#[cfg(unix)]
fn observe_file(
    root_fd: &rustix::fd::OwnedFd,
    path: &str,
    deadline: Instant,
    limits: Limits,
    blob_object_length: Option<usize>,
    bytes: &mut Vec<u8>,
) -> Result<Option<Content>, String> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, readlinkat_raw, statat};
    use std::{fs, io::Read, os::unix::fs::MetadataExt};
    bytes.clear();
    let mut components: Vec<_> = Path::new(path).components().collect();
    let name = components.pop().ok_or("empty observed path")?.as_os_str();
    let mut directory = rustix::io::dup(root_fd)
        .map_err(|error| format!("cannot open observer directory: {error}"))?;
    for component in components {
        check_deadline(deadline)?;
        directory = match openat(
            &directory,
            component.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(directory) => directory,
            Err(rustix::io::Errno::NOENT) => return Ok(Some(Content::Missing)),
            Err(error) => {
                return Err(format!(
                    "cannot traverse observed path ancestor without following symlinks: {error}; observation is incomplete"
                ));
            }
        };
    }
    let before = match statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(Some(Content::Missing)),
        Err(error) => return Err(format!("cannot inspect observed file: {error}")),
    };
    if before.st_size < 0 {
        return Err("observed file has a negative size; observation is incomplete".into());
    }
    if before.st_size as u64 > limits.max_file_bytes as u64 {
        return Ok(Some(Content::TooLarge));
    }
    let content = |bytes: &[u8], kind, executable| {
        check_deadline(deadline)?;
        Ok(Some(Content::Read(ReadFile {
            digest: crate::ids::sha256::digest(bytes),
            kind,
            executable,
            blob: blob_object_length
                .and_then(|length| blob_id(bytes, length))
                .map(Into::into),
        })))
    };
    match FileType::from_raw_mode(before.st_mode) {
        FileType::Symlink => {
            bytes.resize(limits.max_file_bytes.saturating_add(1).min(8192), 0);
            let length = readlinkat_raw(&directory, name, &mut bytes[..])
                .map_err(|error| format!("cannot read observed symlink text: {error}"))?;
            if length == bytes.len() || length > limits.max_file_bytes {
                return Err(
                    "Git observation symlink byte bound exceeded; observation is incomplete".into(),
                );
            }
            bytes.truncate(length);
            match statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(after)
                    if before.st_dev == after.st_dev
                        && before.st_ino == after.st_ino
                        && before.st_size == after.st_size
                        && before.st_mode == after.st_mode =>
                {
                    content(bytes, FileKind::Symlink, false)
                }
                _ => Ok(None),
            }
        }
        FileType::RegularFile => {
            let fd = match openat(
                &directory,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(error) => {
                    return Err(format!(
                        "cannot open observed file without following symlinks: {error}"
                    ));
                }
            };
            let mut file = fs::File::from(fd);
            let initial = file
                .metadata()
                .map_err(|error| format!("cannot inspect observed file: {error}"))?;
            if !initial.is_file()
                || initial.dev() != stat_device(&before)
                || initial.ino() != before.st_ino
            {
                return Ok(None);
            }
            if initial.nlink() != 1 {
                return Err("hard-linked file is unsupported; observation is incomplete".into());
            }
            let mut chunk = [0_u8; 64 * 1024];
            loop {
                check_deadline(deadline)?;
                let count = match file.read(&mut chunk) {
                    Ok(count) => count,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(format!("cannot read observed file: {error}")),
                };
                if count == 0 {
                    break;
                }
                if bytes.len().saturating_add(count) > limits.max_file_bytes {
                    return Ok(None);
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            let after = file
                .metadata()
                .map_err(|error| format!("cannot recheck observed file: {error}"))?;
            let same = |now: &rustix::fs::Stat| {
                initial.dev() == stat_device(now) && initial.ino() == now.st_ino
            };
            if initial.len() != after.len()
                || initial.mtime() != after.mtime()
                || initial.mtime_nsec() != after.mtime_nsec()
                || initial.ctime() != after.ctime()
                || initial.ctime_nsec() != after.ctime_nsec()
                || initial.mode() != after.mode()
                || !statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|now| same(&now))
            {
                return Ok(None);
            }
            content(bytes, FileKind::Regular, initial.mode() & 0o111 != 0)
        }
        _ => Err("special file is unsupported; observation is incomplete".into()),
    }
}

/// `st_dev` is `u64` on Linux and `i32` on macOS; std's `MetadataExt::dev`
/// widens it the same way on both.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
fn stat_device(stat: &rustix::fs::Stat) -> u64 {
    stat.st_dev as u64
}
