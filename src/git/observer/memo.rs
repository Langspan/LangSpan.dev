//! What the last scan of one checkout read, so the next reads only what moved.
//!
//! A scan of an idle checkout used to read and hash every file and run Git
//! some twenty times to learn that nothing had changed. A `Memo` keeps each
//! answer with the file-system stamps of everything it was read from. While
//! every stamp is the same, so is the answer. As in Git's own index, a stamp
//! is trusted only once it is older than the read by `SETTLE`: a write in the
//! same clock tick as the read would otherwise leave no trace.

use super::{FileKind, Limits, Listing, Observed};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

/// How much older than a read a change must be for its stamp to be trusted.
/// Longer than the coarsest file-system clock in use (FAT, 2 s).
const SETTLE: Duration = Duration::from_secs(3);
/// Everything is read again after this long even when no stamp moved, for what
/// no stamp shows: a system configuration file where there was none before, or
/// a write through a memory map that is still open.
const AUDIT_EVERY: Duration = Duration::from_secs(30 * 60);
/// A checkout with more directories or refs than this is listed by Git on
/// every scan.
const MAX_STAMPS: usize = 32 * 1024;

/// What `lstat` says of a path. Equal stamps mean the same, unchanged file.
/// Every field is wide enough for its type on any platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    device: i128,
    inode: i128,
    links: i128,
    mode: i128,
    size: i128,
    modified: (i128, i128),
    changed: (i128, i128),
}

fn wide(field: impl TryInto<i128>) -> i128 {
    field.try_into().unwrap_or(i128::MAX)
}

impl Stamp {
    fn of(stat: &rustix::fs::Stat) -> Self {
        Self {
            device: wide(stat.st_dev),
            inode: wide(stat.st_ino),
            links: wide(stat.st_nlink),
            mode: wide(stat.st_mode),
            size: wide(stat.st_size),
            modified: (wide(stat.st_mtime), wide(stat.st_mtime_nsec)),
            changed: (wide(stat.st_ctime), wide(stat.st_ctime_nsec)),
        }
    }

    /// Whether the last change was more than `settle` before `now_ms`.
    fn settled(&self, now_ms: u64, settle: Duration) -> bool {
        let limit = i128::from(now_ms) - wide(settle.as_millis());
        let limit = (limit.div_euclid(1000), limit.rem_euclid(1000) * 1_000_000);
        self.modified < limit && self.changed < limit
    }
}

struct KeptFile {
    stamp: Stamp,
    digest: String,
    kind: FileKind,
    executable: bool,
    /// The blob ID, for object IDs of its own length.
    blob: Option<String>,
}

struct KeptListing {
    stamps: Stamps,
    identity: crate::git::Identity,
    listing: Rc<Listing>,
    asked: Instant,
}

/// The directories leading to the file last looked at, held open because the
/// next file, in path order, is most often beside it.
#[derive(Default)]
pub(super) struct Near(Vec<(String, rustix::fd::OwnedFd)>);

impl Near {
    /// `directory` below `root`, reached without following a link.
    fn open<'a>(
        &'a mut self,
        root: &'a rustix::fd::OwnedFd,
        directory: &str,
    ) -> Option<&'a rustix::fd::OwnedFd> {
        use rustix::fs::{Mode, OFlags};
        let names = || directory.split('/').filter(|name| !name.is_empty());
        let shared = self
            .0
            .iter()
            .zip(names())
            .take_while(|((held, _), name)| held == name)
            .count();
        self.0.truncate(shared);
        for name in names().skip(shared) {
            let next = rustix::fs::openat(
                self.0.last().map_or(root, |(_, held)| held),
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .ok()?;
            self.0.push((name.to_owned(), next));
        }
        Some(self.0.last().map_or(root, |(_, held)| held))
    }

    /// `path` below `root` itself, not what it links to.
    fn stat(&mut self, root: &rustix::fd::OwnedFd, path: &str) -> Option<rustix::fs::Stat> {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        rustix::fs::statat(
            self.open(root, directory)?,
            name,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .ok()
    }
}

/// The last whole scan of a remembered listing, and what was at every path it
/// names. Belongs to that listing, and goes with it.
struct KeptScan {
    paths: Vec<(String, Option<Stamp>)>,
    limits: Limits,
    snapshot: super::Snapshot,
}

/// What was at every path of a listing when a scan of it began.
pub(super) struct Began {
    paths: Vec<(String, Option<Stamp>)>,
    settled: bool,
}

/// Every path a listing depends on, with what was there.
type Stamps = BTreeMap<PathBuf, Option<Stamp>>;

pub(crate) struct Memo {
    files: HashMap<String, KeptFile>,
    listing: Option<KeptListing>,
    scan: Option<KeptScan>,
    /// What Git said last time. A checkout is stamped only once two scans in
    /// a row say the same, so one that keeps moving pays nothing for it.
    last: Option<Rc<Listing>>,
    /// When stamping this checkout last proved impossible.
    refused: Option<Instant>,
    /// The wall clock when this scan began, in milliseconds. Zero trusts no
    /// stamp, so nothing is kept.
    now_ms: u64,
    /// When everything here was last read afresh.
    since: Instant,
    /// `SETTLE`, except where a test sets another.
    settle: Duration,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            files: HashMap::new(),
            listing: None,
            scan: None,
            last: None,
            refused: None,
            now_ms: 0,
            since: Instant::now(),
            settle: SETTLE,
        }
    }
}

impl Memo {
    /// Start a scan at `now_ms` on the wall clock, from nothing when the last
    /// fresh one is too long ago.
    pub(crate) fn begin(&mut self, now_ms: u64) {
        if self.since.elapsed() >= AUDIT_EVERY {
            *self = Self {
                settle: self.settle,
                ..Self::default()
            };
        }
        self.now_ms = now_ms;
    }

    /// The file at `path` as last read, if it is still the file `stamp` shows.
    fn file(&self, path: &str, stamp: Stamp, object_length: Option<usize>) -> Option<Observed> {
        let kept = self.files.get(path)?;
        if kept.stamp != stamp
            || object_length.is_some() && kept.blob.as_ref().map(String::len) != object_length
        {
            return None;
        }
        Some(Observed {
            version: super::FileVersion {
                digest: Some(kept.digest.clone()),
                kind: kept.kind,
                dirty: false,
                conflicted: false,
            },
            bytes: Vec::new(),
            executable: kept.executable,
            blob: object_length.and_then(|_| kept.blob.clone()),
        })
    }

    /// The file at `path` and its size, if it is still as last read. `None`
    /// says nothing about the file: a held directory may have been replaced,
    /// so anything but the very same file is for a walk from the root to tell.
    pub(super) fn unchanged(
        &self,
        near: &mut Near,
        root: &rustix::fd::OwnedFd,
        path: &str,
        object_length: Option<usize>,
    ) -> Option<(Observed, u64)> {
        if !self.files.contains_key(path) {
            return None;
        }
        let stamp = Stamp::of(&near.stat(root, path)?);
        let size = u64::try_from(stamp.size).ok()?;
        Some((self.file(path, stamp, object_length)?, size))
    }

    /// Keep what a read found, when `before` and `after` it the file was the
    /// same and had been for a while.
    pub(super) fn keep_file(
        &mut self,
        path: &str,
        observed: &Observed,
        before: Option<Stamp>,
        after: Option<Stamp>,
    ) {
        match (&observed.version.digest, before) {
            (Some(digest), Some(stamp))
                if before == after && stamp.settled(self.now_ms, self.settle) =>
            {
                self.files.insert(
                    path.to_owned(),
                    KeptFile {
                        stamp,
                        digest: digest.clone(),
                        kind: observed.version.kind,
                        executable: observed.executable,
                        blob: observed.blob.clone(),
                    },
                );
            }
            _ => {
                self.files.remove(path);
            }
        }
    }

    /// Forget the files a finished scan no longer lists.
    pub(super) fn keep_only(&mut self, files: &BTreeMap<String, super::FileVersion>) {
        if self.files.len() > files.len() {
            self.files.retain(|path, _| files.contains_key(path));
        }
    }

    /// The last listing of `root`, if everything it was read from is as it was.
    pub(super) fn listing(&self, root: &Path) -> Option<(crate::git::Identity, Rc<Listing>)> {
        let kept = self.listing.as_ref()?;
        (kept.identity.root == root && kept.asked.elapsed() < AUDIT_EVERY && self.unmoved())
            .then(|| (kept.identity.clone(), kept.listing.clone()))
    }

    /// The last whole scan of the remembered listing, if every file it names
    /// is as it was. The listing's stamps, just compared, show that no
    /// directory on the way was replaced, so each path can be looked up whole.
    pub(super) fn whole(
        &self,
        root: &rustix::fd::OwnedFd,
        limits: Limits,
    ) -> Option<super::Snapshot> {
        let kept = self.scan.as_ref()?;
        (kept.limits == limits
            && kept
                .paths
                .iter()
                .all(|(path, stamp)| stamp_below(root, path) == *stamp))
        .then(|| kept.snapshot.clone())
    }

    /// Note what is at each of `paths`, all those a remembered listing names,
    /// before they are read.
    pub(super) fn began<'a>(
        &self,
        root: &rustix::fd::OwnedFd,
        paths: impl Iterator<Item = &'a String>,
    ) -> Began {
        let paths: Vec<_> = paths
            .map(|path| (path.clone(), stamp_below(root, path)))
            .collect();
        let settled = paths
            .iter()
            .filter_map(|(_, stamp)| stamp.as_ref())
            .all(|stamp| stamp.settled(self.now_ms, self.settle));
        Began { paths, settled }
    }

    /// Keep `snapshot` when nothing it was read from moved since `began`.
    pub(super) fn keep_whole(
        &mut self,
        root: &rustix::fd::OwnedFd,
        began: Began,
        limits: Limits,
        snapshot: &super::Snapshot,
    ) {
        let still = began.settled
            && began
                .paths
                .iter()
                .all(|(path, stamp)| stamp_below(root, path) == *stamp);
        self.scan = still.then(|| KeptScan {
            paths: began.paths,
            limits,
            snapshot: snapshot.clone(),
        });
    }

    /// Whether everything the kept listing was read from is as it was.
    pub(super) fn unmoved(&self) -> bool {
        self.listing.as_ref().is_some_and(|kept| {
            kept.stamps
                .iter()
                .all(|(path, stamp)| stamp_of(path) == *stamp)
        })
    }

    /// Whether `again`, Git's answer after the scan, is still `listing`. Keeps
    /// it when nothing it was read from moved meanwhile.
    pub(super) fn confirm(
        &mut self,
        identity: &crate::git::Identity,
        listing: &Rc<Listing>,
        again: &Listing,
        deadline: Instant,
        limits: Limits,
    ) -> bool {
        self.listing = None;
        self.scan = None;
        let twice = self.last.as_ref().is_some_and(|last| last == listing)
            && self.refused.is_none_or(|at| at.elapsed() >= AUDIT_EVERY);
        self.last = Some(listing.clone());
        if **listing != *again {
            return false;
        }
        if twice {
            self.stamp(identity, listing, deadline, limits);
        }
        true
    }

    /// Stamp what `listing` was read from, then ask Git once more: an answer
    /// given between two equal sets of stamps belongs to them. The scan itself
    /// is complete, so this takes only half of the time it has left.
    fn stamp(
        &mut self,
        identity: &crate::git::Identity,
        listing: &Rc<Listing>,
        deadline: Instant,
        limits: Limits,
    ) {
        let now = Instant::now();
        let deadline = now + deadline.saturating_duration_since(now) / 2;
        let Some(stamps) = stamps_of(identity, deadline, limits) else {
            self.refused = Some(now);
            return;
        };
        let settled = stamps
            .values()
            .flatten()
            .all(|stamp| stamp.settled(self.now_ms, self.settle));
        if !settled {
            return;
        }
        let same =
            super::listing(&identity.root, deadline, limits).is_ok_and(|now| now == **listing);
        self.listing = same.then(|| KeptListing {
            stamps,
            identity: identity.clone(),
            listing: listing.clone(),
            asked: Instant::now(),
        });
        if !self.unmoved() {
            self.listing = None;
        }
    }
}

/// What is at `path` below `root`, not what it links to.
pub(super) fn stamp_below(root: &rustix::fd::OwnedFd, path: &str) -> Option<Stamp> {
    rustix::fs::statat(root, path, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        .ok()
        .as_ref()
        .map(Stamp::of)
}

/// Git makes and removes lock files in its own directory all the time; the
/// files that matter there are stamped by name, so its own stamp has no times.
fn stamp_of(path: &Path) -> Option<Stamp> {
    let stat = rustix::fs::lstat(path).ok()?;
    let mut stamp = Stamp::of(&stat);
    if path.file_name().is_some_and(|name| name == ".git")
        && rustix::fs::FileType::from_raw_mode(stat.st_mode).is_dir()
    {
        (stamp.links, stamp.size) = (0, 0);
        (stamp.modified, stamp.changed) = ((0, 0), (0, 0));
    }
    Some(stamp)
}

/// Some file systems keep no times for a directory (the root of an exFAT
/// volume), so nothing would show a file added to it.
fn timeless((path, stamp): (&PathBuf, &Option<Stamp>)) -> bool {
    stamp.is_some_and(|stamp| stamp.changed.0 == 0) && !path.ends_with(".git")
}

/// A link's own stamp says nothing of the file it leads to.
fn behind_links(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| path.is_symlink() || path.parent().is_some_and(Path::is_symlink))
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect()
}

/// The stamps of everything a listing is about to be read from. `None` when
/// something about the checkout cannot be stamped; Git is then asked on every
/// scan.
fn stamps_of(identity: &crate::git::Identity, deadline: Instant, limits: Limits) -> Option<Stamps> {
    let mut paths = Vec::new();
    configuration(&identity.root, deadline, limits, &mut paths)?;
    repository(identity, deadline, &mut paths)?;
    let targets = behind_links(&paths);
    paths.extend(targets);
    directories(&identity.root, deadline, limits, &mut paths)?;
    let stamps: Stamps = paths
        .into_iter()
        .map(|path| {
            let stamp = stamp_of(&path);
            (path, stamp)
        })
        .collect();
    (!stamps.iter().any(timeless)).then_some(stamps)
}

/// The files the configuration includes: one that is missing or empty is no
/// origin of a setting, yet matters once it is written.
fn included(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    paths: &mut Vec<PathBuf>,
) -> Option<()> {
    let arguments = [
        "config",
        "--show-origin",
        "--type=path",
        "-z",
        "--get-regexp",
        r"^include(if\..*)?\.path$",
    ];
    let (_, includes) =
        crate::git::run_with_env(root, &arguments, &[], deadline, limits.max_git_output_bytes)
            .ok()?;
    let mut records = includes.split(|byte| *byte == 0);
    while let (Some(origin), Some(entry)) = (records.next(), records.next()) {
        let Some((_, file)) = std::str::from_utf8(entry).ok()?.split_once('\n') else {
            continue;
        };
        let origin = std::str::from_utf8(origin).ok()?.strip_prefix("file:");
        let beside = root.join(origin.unwrap_or_default());
        paths.push(beside.parent().unwrap_or(root).join(file));
    }
    Some(())
}

/// Every configuration file Git reads here, those it would read if they
/// existed, and the ignore and attributes files they name.
fn configuration(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    paths: &mut Vec<PathBuf>,
) -> Option<()> {
    let ask = |args: &[&str]| {
        crate::git::run_with_env(root, args, &[], deadline, limits.max_git_output_bytes).ok()
    };
    let (status, origins) = ask(&["config", "--list", "--show-origin", "--name-only", "-z"])?;
    if !status.success() {
        return None;
    }
    for origin in origins
        .split(|byte| *byte == 0)
        .filter_map(|record| record.strip_prefix(b"file:"))
    {
        let path = root.join(std::str::from_utf8(origin).ok()?);
        if paths.last() != Some(&path) {
            paths.push(path);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".config")));
    paths.push("/etc/gitconfig".into());
    paths.extend(home.map(|home| home.join(".gitconfig")));
    paths.extend(user.iter().map(|user| user.join("git/config")));
    for name in ["git/ignore", "git/attributes"] {
        paths.extend(user.iter().map(|user| user.join(name)));
    }
    for name in ["core.excludesFile", "core.attributesFile"] {
        let (_, file) = ask(&["config", "--type=path", "-z", "--get", name])?;
        if let Some(file) = file.strip_suffix(b"\0").filter(|path| !path.is_empty()) {
            paths.push(root.join(std::str::from_utf8(file).ok()?));
        }
    }
    included(root, deadline, limits, paths)
}

/// Where Git keeps this checkout's HEAD, index and branches, and the object
/// store, without which it reads nothing. A branch that names another ref
/// moves when that one does, so it cannot be stamped.
fn repository(
    identity: &crate::git::Identity,
    deadline: Instant,
    paths: &mut Vec<PathBuf>,
) -> Option<()> {
    let dot_git = identity.root.join(".git");
    let git_dir = if dot_git.is_dir() {
        std::fs::canonicalize(&dot_git).ok()?
    } else {
        let link = std::fs::read_to_string(&dot_git).ok()?;
        std::fs::canonicalize(
            identity
                .root
                .join(link.strip_prefix("gitdir:")?.trim_matches([' ', '\n'])),
        )
        .ok()?
    };
    paths.push(dot_git);
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    if head
        .strip_prefix("ref:")
        .is_some_and(|name| !name.trim().starts_with("refs/heads/"))
    {
        return None;
    }
    for name in [
        "HEAD",
        "index",
        "commondir",
        "config.worktree",
        "info/sparse-checkout",
        "reftable/tables.list",
    ] {
        paths.push(git_dir.join(name));
    }
    let common = &identity.common_dir;
    for name in [
        "config",
        "packed-refs",
        "info",
        "info/exclude",
        "info/attributes",
        "objects/info",
        "reftable",
        "reftable/tables.list",
    ] {
        paths.push(common.join(name));
    }
    let mut waiting = vec![common.join("refs/heads")];
    while let Some(directory) = waiting.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            paths.push(directory);
            continue;
        };
        paths.push(directory);
        for entry in entries {
            within(paths, deadline)?;
            let entry = entry.ok()?;
            if entry.file_type().ok()?.is_dir() {
                waiting.push(entry.path());
            } else {
                let mut start = [0_u8; 4];
                let mut file = std::fs::File::from(
                    rustix::fs::open(
                        entry.path(),
                        rustix::fs::OFlags::RDONLY
                            | rustix::fs::OFlags::NONBLOCK
                            | rustix::fs::OFlags::CLOEXEC,
                        rustix::fs::Mode::empty(),
                    )
                    .ok()?,
                );
                std::io::Read::read_exact(&mut file, &mut start).ok()?;
                if start == *b"ref:" {
                    return None;
                }
                paths.push(entry.path());
            }
        }
    }
    Some(())
}

/// Every directory Git looks in for untracked files: a file that appears or
/// goes changes its directory's stamp. Ignored directories are left out, but
/// not one that is not ignored and holds only ignored files, which `ls-files
/// --ignored --directory` would name too. Another repository inside is walked
/// as well: whether Git looks there depends on that repository being whole.
fn directories(
    root: &Path,
    deadline: Instant,
    limits: Limits,
    paths: &mut Vec<PathBuf>,
) -> Option<()> {
    use std::os::unix::ffi::OsStrExt;
    let overrides = crate::git::filter_overrides(root, deadline).ok()?;
    let mut arguments: Vec<&str> = overrides.iter().map(String::as_str).collect();
    arguments.extend([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignored=matching",
        "--ignore-submodules=all",
        "--no-renames",
    ]);
    let report = super::git_output(root, &arguments, deadline, limits.max_git_output_bytes).ok()?;
    let ignored: std::collections::HashSet<&[u8]> = report
        .split(|byte| *byte == 0)
        .filter_map(|record| record.strip_prefix(b"!! ")?.strip_suffix(b"/"))
        .collect();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(directory) = waiting.pop() {
        within(paths, deadline)?;
        for entry in std::fs::read_dir(&directory).ok()? {
            let entry = entry.ok()?;
            let name = entry.file_name();
            if name == ".git" {
                if directory != root {
                    paths.extend(nested(&entry.path()));
                }
            } else if name == ".gitignore" {
                paths.push(entry.path());
            } else if entry.file_type().ok()?.is_dir() {
                let path = entry.path();
                let relative = path.strip_prefix(root).ok()?.as_os_str().as_bytes();
                if !ignored.contains(relative) {
                    waiting.push(path);
                }
            }
        }
        paths.push(directory);
    }
    Some(())
}

/// What makes `dot_git` a repository of its own, or not: itself and the `HEAD`
/// of the directory it is or names.
fn nested(dot_git: &Path) -> [PathBuf; 2] {
    let named = std::fs::read_to_string(dot_git).unwrap_or_default();
    let head = match (named.strip_prefix("gitdir:"), dot_git.parent()) {
        (Some(target), Some(beside)) => beside.join(target.trim()).join("HEAD"),
        _ => dot_git.join("HEAD"),
    };
    [dot_git.to_path_buf(), head]
}

fn within(paths: &[PathBuf], deadline: Instant) -> Option<()> {
    (paths.len() < MAX_STAMPS && Instant::now() < deadline).then_some(())
}

#[cfg(test)]
#[path = "memo_tests.rs"]
mod tests;
