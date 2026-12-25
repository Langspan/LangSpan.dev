//! Bounded, read-only observations of physical Git workspaces.

pub(crate) mod common;
pub(crate) mod memo;
mod status;

use crate::git::oid::Oid;
pub(crate) use common::{Files, Look};
use langspan_core::FileState;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
    time::Instant,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot<F = BTreeMap<String, FileVersion>> {
    pub root: String,
    pub common_dir: String,
    pub head: Option<String>,
    pub head_tree: Option<String>,
    pub branch: Option<String>,
    pub files: F,
    pub branches: Vec<BranchRecord>,
    /// What this scan listed but did not version, counted by reason.
    pub coverage: langspan_core::ScanCoverage,
    /// Every listed path this scan did not version, for the comparison with
    /// the previous scan only: none of them is a deletion. Not persisted.
    #[serde(skip)]
    pub unobserved: BTreeSet<String>,
    /// The working-tree files among `unobserved` that this scan did not
    /// read, and why: for the index's coverage. Not persisted.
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
    /// Not read yet.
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

/// A project may have any number of files and bytes: a scan is bounded in time
/// alone, and the next one goes on where it stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// A larger file is listed as too large and not read.
    pub max_file_bytes: usize,
    /// The most of an answer of Git that lists neither files nor branches.
    pub max_git_output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 4 * 1024 * 1024,
            max_git_output_bytes: 4 * 1024 * 1024,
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

    use std::os::unix::fs::MetadataExt;
    meta_a.is_dir() && meta_a.dev() == meta_b.dev() && meta_a.ino() == meta_b.ino()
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
    let look = scan_with_memo(root, deadline, &mut memo::Memo::within(limits), true, &[])?;
    Ok(Look::clone(&look).with(|files| files.plain()))
}

struct Candidates {
    paths: BTreeSet<String>,
    folders: BTreeSet<String>,
    coverage: langspan_core::ScanCoverage,
    unobserved: BTreeSet<String>,
}

impl Listing {
    /// What the index holds at `path`, where Git looked and found the same.
    fn unchanged(&self, path: &str) -> Option<Entry> {
        let indexed = self.index.get(path)?;
        let differs = indexed.conflicted || self.status.reported.contains_key(path);
        (!indexed.assumed && !indexed.skip_worktree && !differs).then_some(indexed.entry)
    }

    fn candidates(&self, marks: &[u64]) -> Candidates {
        let (untracked, head_files) = (&self.status.untracked, &self.status.head_files);
        let mut found = Candidates {
            paths: BTreeSet::new(),
            folders: BTreeSet::new(),
            coverage: langspan_core::ScanCoverage::default(),
            unobserved: BTreeSet::new(),
        };
        let own = self.index.own.iter();
        let own = own.filter(|(_, indexed)| indexed.is_some());
        let mut listed: BTreeSet<&str> = own.map(|(path, _)| path.as_str()).collect();
        listed.extend(
            untracked
                .iter()
                .chain(head_files.keys())
                .map(String::as_str),
        );
        let lines = self.index.common.lines.iter().zip(marks);
        let unmarked = lines.filter(|(line, mark)| **mark == 0 && self.index.has(&line.path));
        listed.extend(unmarked.map(|(line, _)| &*line.path));
        for path in listed {
            let entry = self.index.get(path);
            let head = head_files.get(path).and_then(Option::as_ref);
            let within = path.trim_end_matches('/');
            let named = langspan_core::validate_observed_file(within, &FileState::Missing).is_ok();
            let entries = entry.as_ref().map(|indexed| &indexed.entry).into_iter();
            if within != path || entries.chain(head).any(|entry| entry.mode == Mode::Gitlink) {
                found.coverage.submodules += 1;
                if named {
                    memo::name(&mut found.coverage.submodule_paths, within);
                }
                found.unobserved.insert(path.to_owned());
            } else if entry.is_some_and(|indexed| indexed.skip_worktree) {
                found.coverage.skip_worktree += 1;
                found.unobserved.insert(path.to_owned());
            } else if !named {
                found.coverage.unreadable += 1;
                found.unobserved.insert(path.to_owned());
            } else {
                found.paths.insert(path.to_owned());
            }
        }
        let folders = common::folders_of(found.paths.iter().map(String::as_str)).into_iter();
        let folders = folders.filter(|path| self.index.common.folder(path).is_none());
        found.folders = folders.map(str::to_owned).collect();
        found
    }

    fn changed(&self, path: &str) -> bool {
        self.staged(path) || self.status.reported.contains_key(path)
    }

    fn staged(&self, path: &str) -> bool {
        self.status.head_files.contains_key(path) || !self.index.has(path)
    }

    fn has(&self, path: &str) -> bool {
        self.index.has(path) || self.status.untracked.contains(path)
    }

    fn lists(&self, other: &Self) -> bool {
        self.index == other.index
            && self.status.head_files == other.status.head_files
            && self.status.untracked == other.status.untracked
    }

    fn refs(
        &self,
    ) -> (
        &Option<String>,
        &Option<String>,
        &Option<String>,
        &[BranchRecord],
    ) {
        let status = &self.status;
        (
            &status.head,
            &status.branch,
            &self.head_tree,
            &self.branches,
        )
    }

    /// Whether `content` is what the index holds, so that Git names the file
    /// as soon as it is not.
    fn vouches(&self, path: &str, content: &Content) -> bool {
        let indexed = self.index.get(path);
        indexed.is_some_and(|indexed| {
            let entry = &indexed.entry;
            !indexed.conflicted
                && matches!(content, Content::Read(read)
                    if read.kind == entry.kind()
                        && (read.kind != FileKind::Regular
                            || read.executable == (entry.mode == Mode::Executable))
                        && read.blob.as_deref() == Some(&*entry.object))
        })
    }

    /// What was read at `path` as a scan reports it, and the blob `HEAD` has
    /// there when a regular file differs from it.
    fn version(&self, path: &str, content: Option<&Content>) -> (FileVersion, Option<String>) {
        let indexed = self.index.get(path);
        let read = match content {
            Some(Content::Read(read)) => Some(read),
            _ => None,
        };
        let clean = !self.staged(path) && content.is_some_and(|read| self.vouches(path, read));
        let version = FileVersion {
            digest: read.map(|read| crate::ids::sha256::hex(&read.digest)),
            kind: read.map_or(FileKind::Missing, |read| read.kind),
            dirty: !clean,
            conflicted: indexed.as_ref().is_some_and(|indexed| indexed.conflicted),
        };
        let head = match self.status.head_files.get(path) {
            Some(head) => head.as_ref(),
            None => indexed.as_ref().map(|indexed| &indexed.entry),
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

fn open_root(root: &Path) -> Result<rustix::fd::OwnedFd, crate::git::GitError> {
    use rustix::fs::{Mode, OFlags};
    Ok(rustix::fs::open(
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("cannot open physical workspace: {error}"))?)
}

const LOOKS: u32 = 3;

/// `scan_with_limits`, reading only what `memo` and `others` have not. Until
/// every file has been read the answer names what is still unread. Unless
/// `ask`, the files are those Git listed last.
pub(crate) fn scan_with_memo(
    root: &Path,
    deadline: Instant,
    memo: &mut memo::Memo,
    mut ask: bool,
    others: &[&memo::Memo],
) -> Result<std::sync::Arc<Look>, crate::git::GitError> {
    check_deadline(deadline)?;
    let mut looks = LOOKS;
    ask |= memo.held_moves;
    loop {
        let refs = memo.refs();
        let before = memo::stamps(&refs);
        if ask {
            memo.look(root, deadline, others)?;
        }
        let read = memo.read(None, deadline, others)?;
        (ask, looks) = (true, looks - 1);
        if looks == 0 || before == memo::stamps(&refs) && memo.settled() {
            return Ok(memo.publish(read));
        }
    }
}

/// None where `named` may not show all that changed: that takes a scan.
pub(crate) fn look_at(
    named: &[String],
    deadline: Instant,
    memo: &mut memo::Memo,
    others: &[&memo::Memo],
) -> Option<std::sync::Arc<Look>> {
    let whole = memo.may_look_at(named);
    let read = whole.then(|| memo.read(Some(named), deadline, others));
    let read = read?.ok()?;
    memo.may_look_at(named).then(|| memo.publish(read))
}

/// The files in `root` that Git neither tracks nor ignores.
pub(crate) fn untracked(
    root: &Path,
    deadline: Instant,
) -> Result<BTreeSet<String>, crate::git::GitError> {
    let place = status::Place::of(root, (deadline, Limits::default()))?;
    let filters = crate::git::filter_overrides(&place.identity.root, deadline)?;
    Ok(status::ask(&place, &filters, &place.index, deadline)?.untracked)
}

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

pub(crate) fn worktree_changes(
    root: &Path,
    expected_repository: &str,
    deadline: Instant,
) -> Result<Option<BTreeSet<String>>, crate::git::GitError> {
    let identity = crate::git::identity(root, deadline)?;
    let repository = identity.common_dir.to_str().map(repository_id);
    if !same_root(root, &identity.root) || repository.as_deref() != Some(expected_repository) {
        return Ok(None);
    }
    changed_paths(&identity.root, deadline).map(Some)
}

/// The paths `git status` reports as changed: staged, modified in the
/// working tree, unmerged or untracked. Submodules are ignored and every
/// configured filter is switched off, so no repository program runs.
fn changed_paths(root: &Path, deadline: Instant) -> Result<BTreeSet<String>, crate::git::GitError> {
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
    let mut changed = BTreeSet::new();
    crate::git::records(root, &raw(&arguments), &[], deadline, |record| match record
        .split_at_checked(3)
    {
        Some((letters, path)) if letters.ends_with(b" ") && !path.is_empty() => {
            changed.insert(path_text(path)?);
            Ok(())
        }
        _ => Err("Git status enumeration is malformed".into()),
    })?;
    Ok(changed)
}

/// Content observations carry no author. A hook can be related evidence only;
/// its presence must not change this diff into an authorship assertion.
pub fn diff(previous: &Option<Snapshot>, current: &Snapshot) -> Vec<Change> {
    let look = |scan: &Snapshot| scan.clone().with(Files::from);
    diff_from(previous.as_ref().map(look).as_ref(), &look(current))
}

pub(crate) fn diff_from(previous: Option<&Look>, current: &Look) -> Vec<Change> {
    let Some(previous) = previous.filter(|previous| {
        previous.root == current.root && previous.common_dir == current.common_dir
    }) else {
        return current
            .files
            .iter()
            .filter(|(_, version)| version.dirty || version.kind == FileKind::Missing)
            .map(|(path, version)| Change {
                path: path.to_owned(),
                before: None,
                after: Some(version),
                before_unknown: true,
            })
            .collect();
    };
    let unknown = |path: &str| {
        let unobserved = &previous.unobserved;
        previous.coverage.is_partial() && (unobserved.is_empty() || left_out(unobserved, path))
    };
    let mut changes = Vec::new();
    for (path, before, after) in previous.files.changes(&current.files) {
        let before_unknown = before.is_none() && unknown(path);
        let changed = match &after {
            None => !left_out(&current.unobserved, path),
            Some(after) if before_unknown => after.dirty || after.kind == FileKind::Missing,
            Some(_) => true,
        };
        let same = content_identity(before.as_ref()) == content_identity(after.as_ref());
        if changed && (before_unknown || !same) {
            changes.push(Change {
                path: path.to_owned(),
                before,
                after,
                before_unknown,
            });
        }
    }
    changes
}

/// Whether `path`, or a folder it is in, was listed and not versioned: what is
/// in a repository inside this one is not gone.
pub(crate) fn left_out(unobserved: &BTreeSet<String>, path: &str) -> bool {
    unobserved.contains(path)
        || path
            .match_indices('/')
            .any(|(end, _)| unobserved.contains(&path[..=end]))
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

/// No setting of the repository runs a program or changes what is compared.
const RAW: &str = "--no-replace-objects --literal-pathspecs \
    -c core.trustctime=true -c core.checkStat=default -c core.fileMode=true \
    -c core.symlinks=true -c core.autocrlf=false -c core.attributesFile=/dev/null \
    -c core.hooksPath=/dev/null -c hook.post-index-change.enabled=false \
    -c core.splitIndex=false -c core.fsmonitor=false -c status.showUntrackedFiles=all \
    -c status.showStash=false";

fn raw<'a>(args: &[&'a str]) -> Vec<&'a str> {
    RAW.split_whitespace().chain(args.iter().copied()).collect()
}

fn git_output(root: &Path, args: &[&str], within: (Instant, Limits)) -> Result<Vec<u8>, String> {
    crate::git::output(root, &raw(args), within.0, within.1.max_git_output_bytes)
        .map_err(String::from)
}

struct Listing {
    head_tree: Option<String>,
    branches: Vec<BranchRecord>,
    index: std::sync::Arc<common::Over<Indexed>>,
    status: status::Status,
}

/// The local branches. Git tells what each points to from its refs alone; only
/// a commit that `known` has not is opened for its tree.
fn branches(
    root: &Path,
    known: &[&[BranchRecord]],
    deadline: Instant,
) -> Result<Vec<BranchRecord>, crate::git::GitError> {
    let arguments = [
        "for-each-ref",
        "--sort=refname",
        "--format=%(refname)%00%(objectname)%00",
        "refs/heads/",
    ];
    let listed = crate::git::output(root, &raw(&arguments), deadline, usize::MAX)?;
    let mut branches = parse_branches(&listed)?;
    let known = known.iter().copied().flatten();
    let known = known.map(|old| (old.commit.clone(), old.tree.clone()));
    let mut trees: BTreeMap<String, String> = known.collect();
    let commits = branches.iter().map(|branch| &branch.commit);
    let new: BTreeSet<_> = commits
        .filter(|new| !trees.contains_key(*new))
        .cloned()
        .collect();
    if !new.is_empty() {
        let arguments = raw(&["cat-file", "--batch-check=%(objectname)"]);
        let asked = new
            .iter()
            .map(|commit| format!("{commit}^{{tree}}\n"))
            .collect();
        let (_, told) =
            crate::git::run_with_input(root, &arguments, &[], asked, deadline, usize::MAX)?;
        let told = String::from_utf8_lossy(&told);
        trees.extend(new.into_iter().zip(told.lines().map(str::to_owned)));
    }
    for branch in &mut branches {
        branch.tree = trees.get(&branch.commit).cloned().unwrap_or_default();
        validate_object(&branch.tree)?;
    }
    Ok(branches)
}

fn head_tree(
    root: &Path,
    head: Option<&String>,
    branches: &[BranchRecord],
    within: (Instant, Limits),
) -> Result<Option<String>, String> {
    let Some(head) = head else {
        return Ok(None);
    };
    if let Some(branch) = branches.iter().find(|branch| branch.commit == *head) {
        return Ok(Some(branch.tree.clone()));
    }
    let arguments = ["rev-parse", "--verify", &format!("{head}^{{tree}}")];
    let told = git_output(root, &arguments, within)?;
    let tree = optional_line(told)?.ok_or("Git HEAD tree is missing; observation is incomplete")?;
    validate_object(&tree)?;
    Ok(Some(tree))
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

/// A name that is not UTF-8 ends in a byte no file key has: it is left out.
fn listed_name(bytes: &[u8]) -> Result<String, String> {
    match String::from_utf8_lossy(bytes) {
        std::borrow::Cow::Owned(lossy) => Ok(lossy + "\0"),
        std::borrow::Cow::Borrowed(name) => path_text(name.as_bytes()),
    }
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

#[derive(Clone, PartialEq, Eq)]
struct Indexed {
    entry: Entry,
    conflicted: bool,
    /// Outside a sparse checkout (`S` in `ls-files -t`).
    skip_worktree: bool,
    /// Git was told to take it as unchanged, and does not look at it.
    assumed: bool,
}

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
    at: &Path,
    deadline: Instant,
) -> Result<BTreeMap<String, Indexed>, crate::git::GitError> {
    let mut entries: BTreeMap<String, Indexed> = BTreeMap::new();
    let arguments = ["ls-files", "--cached", "--stage", "-v", "-z"];
    let at = [("GIT_INDEX_FILE", at.as_os_str())];
    crate::git::records(root, &raw(&arguments), &at, deadline, |record| {
        let (fields, path) = fields(record)?;
        let [status, mode, object, stage @ ("0" | "1" | "2" | "3")] = fields[..] else {
            return Err("Git index enumeration is malformed".into());
        };
        if !matches!(status, "H" | "M" | "S" | "h" | "m" | "s") {
            return Err("Git index entry status is unsupported; observation is incomplete".into());
        }
        let entry = Entry::new(mode, object)?;
        entries
            .entry(listed_name(path)?)
            .and_modify(|existing| existing.conflicted = true)
            .or_insert(Indexed {
                entry,
                conflicted: stage != "0",
                skip_worktree: status.eq_ignore_ascii_case("S"),
                assumed: status.starts_with(|tag: char| tag.is_ascii_lowercase()),
            });
        Ok(())
    })?;
    Ok(entries)
}

fn parse_branches(bytes: &[u8]) -> Result<Vec<BranchRecord>, String> {
    let mut branches = Vec::new();
    if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        return Err("Git branch enumeration is incomplete".into());
    }
    for record in bytes
        .split(|byte| *byte == b'\n')
        .filter(|record| !record.is_empty())
    {
        let fields: Vec<_> = record.split(|byte| *byte == 0).collect();
        if fields.len() != 3 || !fields[2].is_empty() {
            return Err("Git branch enumeration is malformed".into());
        }
        let text =
            |bytes| std::str::from_utf8(bytes).map_err(|_| "Git branch metadata is not UTF-8");
        let name = text(fields[0])?
            .strip_prefix("refs/heads/")
            .ok_or("Git returned a non-local branch")?;
        let commit = text(fields[1])?;
        validate_object(commit)?;
        if name.is_empty() {
            return Err("Git branch name is empty".into());
        }
        branches.push(BranchRecord {
            name: name.into(),
            commit: commit.into(),
            tree: String::new(),
        });
    }
    Ok(branches)
}

enum Content {
    Missing,
    TooLarge,
    Unreadable,
    Read(ReadFile),
}

#[derive(Clone, PartialEq)]
struct ReadFile {
    digest: [u8; 32],
    size: u64,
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

fn observe_file(
    root_fd: &rustix::fd::OwnedFd,
    path: &str,
    deadline: Instant,
    limits: Limits,
    blob_object_length: Option<usize>,
    bytes: &mut Vec<u8>,
) -> Result<Option<Content>, String> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, readlinkat_raw, statat};
    const ODD: Result<Option<Content>, String> = Ok(Some(Content::Unreadable));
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
            Err(_)
                if statat(&directory, component.as_os_str(), AtFlags::SYMLINK_NOFOLLOW)
                    .is_ok_and(|now| FileType::from_raw_mode(now.st_mode).is_file()) =>
            {
                return Ok(Some(Content::Missing));
            }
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
        Err(_) => return ODD,
    };
    if before.st_size as u64 > limits.max_file_bytes as u64 {
        return Ok(Some(Content::TooLarge));
    }
    let content = |bytes: &[u8], kind, executable| {
        check_deadline(deadline)?;
        Ok(Some(Content::Read(ReadFile {
            digest: crate::ids::sha256::digest(bytes),
            size: bytes.len() as u64,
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
            let Ok(length) = readlinkat_raw(&directory, name, &mut bytes[..]) else {
                return ODD;
            };
            if length == bytes.len() || length > limits.max_file_bytes {
                return ODD;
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
                Err(_) => return ODD,
            };
            let mut file = fs::File::from(fd);
            let Ok(initial) = file.metadata() else {
                return ODD;
            };
            if !initial.is_file()
                || initial.dev() != stat_device(&before)
                || initial.ino() != before.st_ino
            {
                return Ok(None);
            }
            if initial.nlink() != 1 {
                return ODD;
            }
            let mut chunk = [0_u8; 64 * 1024];
            loop {
                check_deadline(deadline)?;
                let count = match file.read(&mut chunk) {
                    Ok(count) => count,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return ODD,
                };
                if count == 0 {
                    break;
                }
                if bytes.len().saturating_add(count) > limits.max_file_bytes {
                    return Ok(None);
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            let Ok(after) = file.metadata() else {
                return ODD;
            };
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
        _ => ODD,
    }
}

/// `st_dev` is `u64` on Linux and `i32` on macOS; std's `MetadataExt::dev`
/// widens it the same way on both.
#[allow(clippy::unnecessary_cast)]
fn stat_device(stat: &rustix::fs::Stat) -> u64 {
    stat.st_dev as u64
}
